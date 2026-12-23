// Asks a dsh session for its final report again when the reply has no status line on top.
// Triage reads a reply as a report only when it opens with that line.
import { randomUUID } from "node:crypto";

const STATUS = /^[\s*_`#]*[A-Z0-9_]*_STATUS[ \t*_`#]*:[ \t*_`#]*(?:complete|agent-done|incomplete)(?![a-z-])/;
const GOAL_MARKER = "TRIAGE_GOAL_DONE";
// The wording of the prompts in src/cards/dsh_track.rs, which tell a phase how to end its reply.
const PLANNER_PROMPT = "End the reply with the line TRIAGE_PLAN_READY";
const GOAL_PROMPT = `End your reply with the line ${GOAL_MARKER}`;
const SOURCE = "triage-final-report";

const textOf = (message) => message.content.filter((block) => block.type === "text").map((block) => block.text).join("");

/** The request a session's events call for, or undefined when its last reply can stand. */
export function reportRequest(events) {
	let briefed = false;
	let goal = false;
	let settled = false;
	let reported = false;
	let reply = "";
	for (const { type, data } of events) {
		if (type === "assistant/message") {
			reply = textOf(data.message);
			reported ||= STATUS.test(reply);
		} else if (type === "user/message" && data.source.kind === SOURCE) {
			settled = true;
		} else if (type === "user/message" && data.source.kind === "user") {
			const prompt = textOf(data);
			if (prompt.includes(PLANNER_PROMPT)) return undefined;
			const brief = prompt.includes("ENVOY_STATUS");
			briefed ||= brief;
			goal = prompt.includes(GOAL_PROMPT);
			// A session that has reported owes nothing for a later question.
			settled = reported && !goal && !brief;
			reply = "";
		}
	}
	// Triage itself continues a goal whose reply lacks the marker.
	if (!briefed || settled || STATUS.test(reply) || (goal && !reply.includes(GOAL_MARKER))) return undefined;
	return [
		"Triage could not read your last reply as the final report, because its first line is not the status line.",
		"If a part of the brief is still open and nothing outside this session blocks it, finish it first.",
		"Then send the whole final report again in the format the brief sets.",
		"Its first line is `ENVOY_STATUS: complete`, `ENVOY_STATUS: agent-done` or `ENVOY_STATUS: incomplete`. Put nothing ahead of it.",
		...(goal ? [`${GOAL_PROMPT} on its own line.`] : []),
	].join(" ");
}

export const name = "triage-final-report";

export function apply(ctx) {
	ctx.on("agent/turn-stopping", ({ agent }) => {
		if (agent.session.header.origin === "subagent") return;
		const text = reportRequest(agent.session.snapshotEvents());
		if (text) agent.steer({ id: randomUUID(), role: "user", content: [{ type: "text", text }], source: { kind: SOURCE } });
	});
}
