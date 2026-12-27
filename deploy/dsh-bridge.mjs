// Carries a dsh session's questions to triage and triage's messages into a running turn, over the
// stdio its ACP connection already uses. ACP has a form for neither.
import { randomUUID } from "node:crypto";
import { StringDecoder } from "node:string_decoder";

export const name = "triage-bridge";

export function apply(ctx) {
	const asks = new Map();
	const decoder = new StringDecoder("utf8");
	let tail = "";
	const send = (frame) => process.stdout.write(`${JSON.stringify({ jsonrpc: "2.0", ...frame })}\n`);

	const steer = ({ sessionId, text, replyTo }) => {
		const agent = ctx.get("agents")?.roots().find((candidate) => String(candidate.session.id) === sessionId);
		const steered = agent?.status === "running";
		if (steered) {
			agent.steer({ id: randomUUID(), role: "user", content: [{ type: "text", text }], source: { kind: "user" } });
			// The message takes the place of an answer to an open question.
			for (const ask of [...asks.values()]) ask.reject(new Error("The user sent a message instead of an answer."));
		}
		send({ id: replyTo, result: { steered } });
	};

	const take = (frame) => {
		if (frame.method === "_triage/steer") return steer(frame.params);
		const ask = frame.method ? undefined : asks.get(frame.id);
		if (!ask) return;
		if (frame.result) ask.resolve(frame.result.answers);
		else ask.reject(new Error(frame.error?.message ?? "The question was closed without an answer."));
	};

	const read = (chunk) => {
		const lines = (tail + decoder.write(chunk)).split("\n");
		tail = lines.pop();
		for (const line of lines) {
			let frame;
			try {
				frame = JSON.parse(line);
			} catch {
				continue;
			}
			take(frame);
		}
	};

	// A listener added while plugins load would drain stdin before the ACP connection reads it.
	let reading = false;
	ctx.on("session/event", (session, event) => {
		if (!reading) {
			reading = true;
			process.stdin.on("data", read);
			send({ method: "_triage/ready", params: {} });
		}
		// ACP reports a turn that failed as one that ended.
		if (event.type === "turn/end") {
			send({ method: "_triage/turn-end", params: { sessionId: String(session.id), reason: event.data.reason } });
		}
	});

	// A saved session may name a model the overlay no longer lists. dsh cannot open it on that model.
	ctx.on("agent/created", async ({ agent }) => {
		const chosen = agent.model.current();
		if (!chosen) return;
		try {
			await ctx.get("llm").resolveModelInfo(chosen.provider, chosen.model);
		} catch {
			agent.model.select(ctx.get("agentDefaultModel").currentSelection());
		}
	});

	ctx.on("user-questions/request", (request, next) => {
		if (!request.agent) return next();
		const id = `triage-${randomUUID()}`;
		const params = { sessionId: String(request.agent.session.id), id };
		const answered = new Promise((resolve, reject) => {
			asks.set(id, { resolve, reject });
			request.signal?.addEventListener("abort", () => reject(request.signal.reason), { once: true });
			send({ id, method: "_triage/ask", params: { ...params, questions: request.questions } });
		});
		return answered
			.then((answers) => ({ answers: request.questions.map((question, index) => ({ ...answers[index], id: question.id })) }))
			.finally(() => {
				asks.delete(id);
				send({ method: "_triage/closed", params });
			});
	});
}
