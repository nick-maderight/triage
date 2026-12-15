export default function draftGuard(api) {
  // ACP enters plan mode after loading the tools. Refresh them to expose propose.
  api.on("before_agent_start", () => api.setActiveTools(api.getActiveTools()));
  api.on("tool_call", event => {
    if (event.toolName === "propose") return;
    if (event.toolName === "write" && event.input?.path === "local://PLAN.md") return;
    return { block: true, reason: "Draft sessions can only write their plan and submit it for approval." };
  });
}
