# AI backend design

Every caller submits `ai::Request` to `Workspace::ai_run` and receives an `ai::Run`. The caller polls `ai::Event` values, handles the final `ai::Outcome`, can answer `Event::Question` with `Run::respond(id, Response)`, and can cancel or drop the run. TUI, one-shot CLI and interactive shell share this contract. A frontend never parses ACP, SSE, model tool calls or MCP.

## Boundaries

- `src/ai/session.rs`: validates requests, resolves the profile, owns the worker, applies cancellation/deadlines, assembles the completed conversation and optionally saves F1 history.
- `src/ai/backend/mod.rs`: the internal `Backend` contract, immutable `Task` inputs, `Reply`, shared instructions, result bounding and backend factory.
- `src/ai/backend/direct.rs`: the optional F1-owned agent loop, credential resolution and calls to `ai/provider` adapters.
- `src/ai/backend/opencode/mod.rs`: the optional OpenCode-owned agent loop, isolated task configuration, context preparation and exact model selection.
- `src/ai/backend/opencode/rpc.rs`: process ownership, bounded ACP transport, streamed updates and rejection of native operation requests.
- `src/ai/backend/opencode/mcp.rs`: task-scoped HTTP MCP transport over `ai/tool_session`; no project business logic.
- `src/ai/tool_session.rs`: shared task gateway, capability enforcement, read-evidence ledger, tool-call budgets and committed-change events.
- `src/ai/progress.rs`: bounded visible task/operation summaries; common Plan/Progress events are rendered by all frontends. The shared gateway emits concrete read/search/save targets and exposes update_plan. ACP native plans are adapted to the same types.
- `src/ai/interaction.rs`: typed questions/approval, response validation, one pending interaction, cancellation cleanup and paused-budget accounting.
- `src/ai/dynamic_tools.rs`: thin shared adapters for Dynamic scripts and approval-gated runs.
- `src/api/instrumentation.rs`: frontend-independent script transactions, exact execution snapshots and bounded instrumentation over the existing Frida runner.
- `src/ai/tools.rs`: read schema catalog and validated dispatcher into the application API. Scope/path checks and tool behavior are shared by both backends.

Settings have a defaulted `backend` field (`model-api` or `opencode`) and a defaulted `executable` (`opencode`). Existing version-1 settings load as direct model profiles without migration or credential changes. Provider and endpoint fields apply to model-API profiles; OpenCode profiles use the executable and OpenCode's own authentication. Saving a profile does not start either backend.

## Adding or removing a backend

Implement the internal `Backend` contract in its own module, register it in the factory, and expose its configuration choice in Settings/CLI. Translate its events into the existing Event types. Keep its protocol types inside that module. The frontend analysis calls require no changes.

Use a Cargo feature for the adapter and its dependencies. `ai-opencode` gates all OpenCode ACP/MCP code and its Axum dependency. `ai-model-api` gates the direct agent loop, provider codecs and Reqwest dependency. Either, both or neither can be compiled; persisted profiles remain readable when their adapter is absent, and attempting to run an absent adapter returns an explicit error. Frontend features are independent of backend features.

New project actions belong in the application/domain API. Expose the operation once through the shared tool gateway; both backends receive it automatically. Read operations live in `ai/tools`; annotation capability and source-evidence checks live in `ai/tool_session`. `Workspace::annotate_verified` accepts a source hash/exact quote and uses the existing annotation store. Read-only profiles do not advertise or execute annotation creation. Other access preferences allow additive annotations and revision-checked script saves. Every device run asks for explicit approval; native OpenCode operations remain rejected. No backend or model can manufacture an approval: only the owning frontend can call `Run::respond` with the pending ID and an explicit `Response::Approve`.

## Lifecycle and state

An OpenCode task owns its child process group, ACP reader, temporary workspace and authenticated MCP server. The process uses the supported `opencode acp` interface, with no hosted-endpoint proxying or client impersonation. Native operations ask for permission and F1 returns a rejection; only registered scoped F1 tools run automatically. A shared gateway owns a separate cancellation token for project operations and closes when the task ends. Prompt context contains the current user request, optional exact code selection and bounded prior successful exchanges. Each new F1 task creates a fresh OpenCode session, preventing stale agent state after a profile, project or APK change.

F1 supplies tool-call limits and an active-time deadline; pending user questions and approvals pause that deadline. The clock and pending channel are owned by each Run, independent of backend protocols. Cancellation still interrupts waits. A declined or unattended noninteractive request never starts Frida. Script transactions emit DynamicSaved for frontend refresh. Approved execution captures code/device/intent before asking; bounded worker cleanup owns the native session, while DynamicOutput streams events back to the UI or CLI. OpenCode owns its internal model context, generation limits, credentials and native storage. F1's history setting governs only F1 snapshots. Provider refusals never trigger an automatic model or paid fallback.

## Verification

Unit tests cover ACP initialization/model confirmation, streaming, private-reasoning suppression, native permission rejection, MCP authentication/shared dispatch/tool budgets, context trimming, settings compatibility, process cleanup, verified annotation persistence/undo, manual-annotation preservation, stale/unread source rejection, live TUI refresh, script CAS/path boundaries, typed question/reply validation, paused deadlines and approval/decline using isolated fake ADB/Frida processes. The opt-in live smoke test uses only synthetic project data:

```sh
F1_TEST_OPENCODE=/absolute/path/to/opencode cargo test --lib \
  real_opencode_reads_only_the_fixture_through_f1_tools -- --ignored --nocapture
```

Set `F1_TEST_OPENCODE_MODEL` to test another exact provider/model ID. This makes real provider requests; free availability and limits are controlled by OpenCode. Build checks with each backend omitted verify that no frontend depends on its implementation.

An additional opt-in smoke test exercises source inspection and annotations in synthetic MainActivity/Activity2/Activity2Kt files:

```sh
F1_TEST_OPENCODE=/absolute/path/to/opencode cargo test --lib \
  real_opencode_analyzes_related_classes_and_saves_verified_annotations -- --ignored --nocapture
```

This uses real provider requests on the selected model, with synthetic source fixtures only.

## CodeShare boundary

CodeShare is independent of AI. Its optional `codeshare` feature owns public HTTPS requests, bounded JSON decoding, fingerprints and cancellable workers. Dynamic's shared `import_script` transaction stores reviewed source disabled and preserves existing files. The TUI catalogue and `dynamic codeshare` commands use the same engines. Removing either AI backend does not remove CodeShare, and removing online discovery leaves local Dynamic analysis available.
