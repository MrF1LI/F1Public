# F1

**An Android security testing workspace for macOS and Linux — one application API, a terminal UI, a scriptable CLI, and an interactive command shell.**

F1 organizes multiple APKs per project, decompiles Java and resources with JADX, exposes static metadata, stores code annotations, and connects application data, Logcat, installation, launch, and memory scanning in one workspace.

```sh
# Launch the TUI
f1

# Work from your normal shell
f1 project create --name "FirstProject" --apk "$HOME/Downloads/test.apk"
f1 project use "FirstProject"
f1 show app
f1 show components --exported
f1 search "SharedPreferences"
f1 show file --field sha256 --json

# Or enter an interactive project context
f1 project open "FirstProject"
# FirstProject> apk list
# FirstProject> show app
# FirstProject> exit
```

## Report data

“Save as report data” creates a uniquely named Markdown evidence file under `<project>/Report/Data/`. Files contain only a fenced XML, Java or JavaScript snippet, without headings or source metadata. Repeated saves never overwrite previous evidence.

- Static Main Components: Enter → Save as report data saves the complete original manifest element, including attributes and intent filters.
- Static Permissions: Enter opens Permission details / Save as report data; reporting saves the original `<uses-permission>` element.
- Decompiler: select code with the existing visual/keyboard/mouse controls, then open the selection menu and choose Save as report data.
- Dynamic Frida editor: outside edit mode, `v` selects characters and `V` selects lines; arrows/hjkl extend the selection, Shift+arrows can begin selection, and Ctrl+A selects the script. Mouse drag also selects. Enter/`a` or right-click opens Copy / Save as report data. Esc cancels selection and `e` resumes editing. Selected text is preserved exactly, including Unicode and tabs.

The CLI and shell use the same report writer:

```sh
f1 report component com.example.MainActivity
f1 report permission android.permission.CAMERA
f1 report code sources/com/example/MainActivity.java --start-line 10 --end-line 25
f1 report script hooks.js --start-line 1 --end-line 20
```

During project creation or APK import, the import screen shows a progress bar and current file/stage: metadata, copy/hash, JADX, publication. When JADX supplies percentages in its log, its part of the bar advances from those values. Otherwise progress stays at the current import stage rather than inventing a completion percentage. Multi-APK imports share an overall stage-weighted total.

## API endpoint inventory

Open **API** after Device (`5`). On first use, F1 discovers endpoints in the current APK's decompiled Java/Kotlin sources in the background. `r` rescans, `c` cancels, `/` searches the table live, `f` opens exact Method / Origin / URL status filters, and `s` sorts by Method, Path / URL, Confirmed base URL (ascending/descending, or original inventory order). Search and metadata filters combine. Arrows select a finding, and Tab cycles through four modules: endpoint table and code snippet on the left (40%), Request above Response on the right (60%). Enter opens an actions dropdown: **Go to declaration**, **Copy as Burp request**, **Copy as curl**. Filter values appear automatically next to the selected field; Right/Tab enters the values, Left returns, Enter chooses and Esc closes. Sorting keeps the selected endpoint and never changes the saved inventory order. The table shows Method, Path / URL and Confirmed base URL. The preview shows only a short syntax-highlighted declaration snippet with line numbers; URL candidates, notes and metadata remain available through the shared API/CLI. `e` opens the selected endpoint’s edit form; Ctrl+S saves changes without changing its identity or declaration. `n` adds a manual endpoint (method, path/full URL, optional base URL, notes); Tab moves fields, Ctrl+S saves, Esc cancels. `d` removes a finding after confirmation. Edits and removals of code findings survive rescans while the original finding and source hash remain unchanged; when source changes they are reconsidered. Review adjustments and evidence are saved with the inventory.

Discovery is offline and does not call AI or contact the app's servers. The comment-aware lexer recognizes Retrofit `@GET`, `@POST`, `@PUT`, `@PATCH`, `@DELETE`, `@HEAD`, `@OPTIONS`, `@QUERY`, and `@HTTP`, including qualified annotations, named arguments, literal concatenations, Java string escapes, Kotlin import aliases and resolvable constants. Ordinary verb annotations no longer require an import statement. Retained method-annotation declarations and request-dispatch branches can recover renamed annotations and their HTTP verbs; unresolved route-like annotations remain explicitly marked candidates with method `UNKNOWN`. It finds `.baseUrl(...)` configuration, simple builder/receiver-to-`.create(Service.class)` bindings (including Kotlin `::class.java`), and explicit `.url(...)`, `new URL(...)`, and `loadUrl(...)` construction sites. A separate HTTP string-literal pass, inspired by [MobSF’s source URL extraction](https://github.com/MobSF/Mobile-Security-Framework-MobSF/blob/master/mobsf/StaticAnalyzer/views/common/shared_func.py), also finds addresses outside recognized request-builder calls. These are `url-literal` candidates with source evidence, not confirmed requests. Comments are excluded and duplicate literals are collapsed. Unproven request methods are `UNKNOWN`. Dynamic `@Url` and unresolved expressions are kept as such. Full URLs obey relative/leading-slash resolution and preserve `{path}` placeholders.

The preview shows the saved source excerpt, location and provenance, plus separate Retrofit base-URL candidates. A candidate is **not** automatically assigned to every endpoint. Complex DI, runtime/decrypted values, unresolved obfuscated annotations and other networking libraries can require manual investigation; static analysis cannot guarantee every runtime endpoint. Scans use a dedicated iterative traversal of `Decompiler/sources/`, excluding resources and metadata; they do not inherit the interactive browser’s 50,000-entry/64-level limits. The initial pass extracts literal endpoints and URL candidates while recording only class-to-file locations and source hashes. Later passes visit possible service/configuration files and resolve referenced definitions on demand. Unrelated assignments are never added to a global constant index. Source and resolved-value caches evict entries and recompute when needed; their size does not abort extraction. Cycles, missing definitions and unsupported expressions leave explicit unresolved findings and set `enrichment_incomplete` in the saved inventory; the TUI reports “some values unresolved.” Individual reads remain limited to 2 MiB and findings to 20,000. Progress counts reads across passes; the final file count is unique successfully indexed files. Unreadable/unsupported files are counted. Cancellation or changes to source used by the analysis preserve the previous inventory. Successful extraction and optional expression enrichment are separate; an unresolved expression does not discard direct endpoints. Findings are stored per APK in `Android/PACKAGE/API/endpoints.json`. Rescanning refreshes code findings, preserves manual/AI entries and reapplies review adjustments whose original source is unchanged. Source evidence is a snapshot; rescan after editing/re-decompiling code.

**Shift+Enter** on the table opens its own dropdown: **AI → Analyze and clean**, **Export endpoints for Burp**, and **Dynamic analysis**. The selected endpoint’s Enter menu also offers Dynamic analysis; capture observes the selected APK, not only that row. The AI review task uses the dedicated `endpoint-review` skill. It can paginate existing findings, read declarations and configuration/DI/callers, and apply `update_api_endpoint` / `remove_api_endpoint` with a current endpoint revision and observed, exact source evidence. Corrections retain the declaration and separate validation evidence. It cannot execute requests or device/host commands. A writable AI profile is required for changes; read-only profiles can inspect findings. Uncertain paths/domains remain unresolved, and punctuation/query syntax such as `.?parameter=value` is preserved unless source proves a correction. Progress shows inspected files and mutations, and the inventory reloads when the task finishes. The same task is available as `api review` in CLI and shell.

**Request replay:** selecting an endpoint fills a raw HTTP request and target. In Request, `e` or Enter edits headers/body, `t` edits the target, Esc leaves editing, and `r` restores the selected endpoint’s captured request when available, otherwise its template. **Shift+Enter** in Request opens its one-item **Send request** dropdown, including during editing. F5 (or Ctrl+Enter) explicitly sends; `c` cancels. Typing, selecting, exporting and AI review never send requests. Response shows status, headers, body and elapsed time. Replay runs on a background worker, keeps TLS verification, does not follow redirects, computes Content-Length from the edited body, times out after 30 seconds and limits responses to 2 MiB (binary bodies are shown as base64). Replace unknown-value and `{path}` placeholders before sending. The independent `api-http` feature enables transport; source analysis and inventory operations work without it or AI.

**Burp export:** the table action exports the full saved inventory as a uniquely named `Android/PACKAGE/API/endpoints-*.har` file and reports its path. [Burp supports HAR files as API input](https://portswigger.net/burp/documentation/dast/user-guide/scanning-apis/adding-apis/adding-single-api). Endpoints with captured requests export their observed URL, headers and captured body. Other endpoints export request templates for confirmed URLs with known methods; unresolved findings are skipped and listed in HAR metadata. No responses are fabricated: response status is 0 with “Response not captured” for observations or “Not sent” for templates. HAR metadata distinguishes observed requests, incomplete bodies and unsent templates; a request observation alone does not prove a successful server response.

**Dynamic API analysis:** choose **Dynamic analysis → Capture running application** or **Spawn and capture**. This reuses the existing Frida device/session/Java-bridge lifecycle, scoped to the current APK. It does not change Android proxy or certificate settings. Generate traffic in the app; methods, observed URLs and requests are merged in the background. Stop through the same menu or `c`; leaving the page keeps capture running, changing APK/project or quitting cancels the session. Attach can wait up to 30 seconds for the app to start. Use the existing `F1_FRIDA_PYTHON` / matching Frida server or Gadget setup.

The bundled [Frida Java hooks](https://frida.re/docs/javascript-api/) observe supported OkHttp/Retrofit network interceptors and Android HttpURLConnection clients. They call each original method once, do not replace TLS checks, and retry installation for late-loaded supported classes. This is not a universal packet sniffer: native/Cronet/QUIC stacks, renamed networking libraries and other app processes can need a proxy capture. HttpURLConnection streaming bodies are marked incomplete. OkHttp one-shot/duplex, unknown-length or over-32-KiB bodies are not consumed a second time. Incomplete or binary bodies have explicit replacement markers in the Request pane; F1 does not silently send those placeholders.

Matching first considers exact observed URLs, then anchored Retrofit route templates and proven/inferred path prefixes. It preserves query punctuation, fills UNKNOWN methods, adds missing bases and retains declaration evidence. Distinct known methods, conflicting known hosts, ambiguous templates and path-prefix lookalikes do not overwrite each other; unmatched observations become Traffic-origin entries. Source-backed matches survive rescans of unchanged source. The latest reusable request is stored separately in bounded, content-addressed `Android/PACKAGE/API/Requests/*.json` snapshots, so bodies are not duplicated into the inventory or AI’s endpoint list. Superseded snapshots are pruned under the inventory lock. Captured headers may include the app’s authentication; they stay in local project files.

For other HTTP stacks, export actual requests from your proxy as HAR and run `f1 api import-har capture.har`. This uses the same matching and persistence API, including HTTP/2 authority, cookies and request bodies. Import accepts at most 2,000 entries / 16 MiB and never sends traffic. It rejects F1’s unsent template entries as capture evidence. Bodies are retained up to 32 KiB and headers up to 16 KiB; unsupported/truncated bodies stay explicitly incomplete.

Press `a` to explicitly request optional AI discovery using your configured profile and the **API endpoint discovery** skill. The model can search/read source and save additional findings through `list_api_endpoints` and `save_api_endpoint`, exposed by the existing model-tool/MCP adapters. Saves require a current source hash and an exact unique excerpt the model has read, respect APK scope/read-only policy and retain AI provenance. The API page uses the dedicated `discover-api` task, granting only endpoint-discovery tools. The core inventory works with all AI backends disabled. Discovery does not execute payloads or network/device requests.

```sh
f1 --project Demo api scan
f1 --project Demo api list --json
f1 --project Demo api add --method POST --path 'v1/clients/test/example' --base-url https://api.example.com/
f1 --project Demo api show ENDPOINT_ID
f1 --project Demo api request ENDPOINT_ID --format curl
f1 --project Demo api request ENDPOINT_ID --format burp --copy
f1 --project Demo api edit ENDPOINT_ID --path 'v1/test.?parameter=value' --base-url https://api.example.com/
f1 --project Demo api review --profile MyAI
f1 --project Demo api export
f1 --project Demo api capture --spawn --duration 60
f1 --project Demo api import-har capture.har
f1 --project Demo api send --target https://api.example.com/ --file request.http
f1 --project Demo api remove ENDPOINT_ID
f1 --project Demo ai ask 'Find and save additional source-supported API endpoints' --skill endpoints
```

Request exports are offline templates, using the first confirmed URL when several are available. Missing values remain explicit `REPLACE_WITH_HOST`, `REPLACE_WITH_PATH` or `REPLACE_WITH_METHOD` placeholders. Scheme, port, query and Retrofit `{parameters}` are preserved; fragments are omitted. Curl arguments are shell-quoted and use `--globoff` for path templates. Authentication, headers and bodies are not inferred from the inventory; fill them in before sending. Exporting or copying never sends a request or executes curl.

The same `api` commands work in `f1 shell`. All frontends use the shared `Workspace` endpoint operations, including `api_endpoint_request`; the standalone `endpoints` module owns discovery, persistence, table projections and request formatting.

## Detected WebViews

The Static page stacks **Application Info** above **File Info** on the left, with **Permissions** on the right. **Main Components** and **Component details** remain below them; **Detected WebViews** spans the bottom.

APK import and decompilation automatically parse Java/Kotlin sources and resource XML, saving `Android/<package>/Static/webviews.json`. Static refresh uses the same parser. Detection resolves `android.webkit.WebView`, explicit/wildcard imports, Kotlin import aliases and project subclass inheritance, and recognizes WebView XML tags/custom view classes. Comments and quoted source strings are excluded. The Java/Kotlin lexer and streaming source walker are shared with endpoint discovery; no AI, external scanner, device or network access is involved. The Android types/layout forms follow the [Android WebView documentation](https://developer.android.com/develop/ui/views/layout/webapps/webview).

Each row is a **source reference**, rather than a runtime instance count: a type declaration, construction, inheritance/type use, static type reference or XML view. Rows retain class/type, detection kind, inferred symbol when available, source path, line/column, snippet and source hash. A detected WebView is not automatically a vulnerability. Reflection, runtime-generated classes, unavailable dependency implementations and non-Android browser engines may remain unresolved.

Tab focuses the module; arrows select, `/` filters live, Enter opens the selected source in Decompiler, and `r` rescans existing projects in the background (`c` cancels). Cancellation preserves the previous inventory. Source navigation rejects stale hashes and asks for a rescan. Existing projects without an inventory show a rescan prompt. Scans wait cancellably for active JADX/rename work to finish.

The scanner visits the full available source tree using streaming passes; it does not reuse the file browser's 50,000-entry cap or build an all-source string-constant index. Files over 2 MiB, unreadable/invalid files and missing source are reflected as partial coverage. Results are capped at 20,000 references and 16 MiB on disk. The JSON report includes coverage counts and notes.

```sh
f1 --project FirstProject analyze webviews --json
f1 --project FirstProject show webviews --json
# Same commands in f1 shell; analyze static also refreshes detection.
```

`Workspace::scan_webviews` and `Workspace::webviews` provide the shared scan/read API. No AI discovery skill or tool was added; AI integration can be added separately later.

## Vulnerability findings and application scans

Open **Vulnerabilities** between API and PoC (`6`; abbreviated **Vulns** on narrow terminals). The table sorts by severity, then CVSS score, highest first. Select a finding to read its Markdown description and source evidence; Enter opens that evidence in Decompiler. Tab changes module, arrows select/scroll, `/` filters live, and `r` reloads. Module focus is remembered when switching pages.

Start a review from **Static → Application Info → Name → Enter → Scan for vulnerabilities**, or use `/scan-vulns -- additional instructions` in the AI panel. Select a writable, tool-enabled AI profile in Settings. The existing cancellable AI worker reviews metadata, manifest/components, API inventory and source/helpers, with task-specific tools for saving findings and optional existing Frida/PoC validation. Runtime checks retain the selected Ask/Auto execution policy. No new external scanner or AI backend is required.

Findings contain a name, severity, CVSS score, optional [CVSS v3.1 base vector](https://www.first.org/cvss/v3.1/specification-document), Markdown description and exact source evidence. F1 verifies that the evidence was read, is unique and still matches its source hash. It validates severity bands and calculates supplied vectors independently. These checks establish source correspondence and scoring consistency; the model's security conclusions still require review. Scans are bounded by the configured tool/context/time limits and do not establish exhaustive coverage. Existing findings are retained, duplicate saves are additive, and cancellation preserves committed findings.

F1 appends a **Scan coverage** summary and a **Missing Tools / Functionality** table to the AI answer, including when a scan stops early. A scan that does not supply coverage is explicitly marked unknown. The latest report and findings are stored per APK under `Android/<package>/Vulnerabilities/scan-report.json` and `findings.json`. Existing code highlights are not automatically classified as scored vulnerabilities.

```sh
f1 --project FirstProject --package com.example vulnerability scan
f1 --project FirstProject --package com.example ai scan --prompt "Prioritize exported components"
f1 vulnerability scan --dry-run --json
f1 vulnerability list --json
f1 vulnerability show 1 --json
f1 vulnerability report --json
# The same commands work inside f1 shell; vuln is an alias for vulnerability.
```

Manual/API consumers can use `vulnerability add sources/Main.java --data finding.json --quote-file evidence.txt`. The data document contains `name`, `severity` (`info`, `low`, `medium`, `high`, `critical`), `cvss_score`, optional `cvss_vector`, and `description`. The quote file must contain an exact, unique code excerpt. `vulnerability edit ID ... --expected-revision REVISION` and `vulnerability remove ID --expected-revision REVISION` require the revision returned by `show`. All frontends use the same Workspace API, storage and validation. Findings remain readable and editable without AI providers compiled or configured.

## PoC notebooks

Open **PoC** between **Vulnerabilities** and **Settings** (`7`; Settings is `8`). Create multiple named notebooks using `n` or **+ New**. Their tabs sit at the bottom; `[` / `]`, Shift+1–9, and mouse clicks switch notebooks. Each notebook can target an APK in the project (`P` changes the target). **Add to PoC** from Static, Decompiler or Dynamic opens a destination picker over the current page. Choose an existing notebook or **+ New PoC** and save; your current file, cursor, selection and editor mode stay in place. Esc cancels without adding a cell. Adding a step never runs it.

Cells are ordered steps:

| Type | Behavior |
| --- | --- |
| Markdown | Explanations and observations; never executes |
| Code evidence | Java, XML, or another source excerpt; never executes |
| Python | Runs Python with unbuffered stdout/stderr |
| Frida | Runs JavaScript through F1's existing Frida bridge, with attach/spawn and optional app wait |
| ADB | Runs one command through the selected ADB device; an initial `adb` is optional |
| Bash | Runs a host Bash script, including tools such as JADX |
| HTTP request | Sends an explicit raw HTTP(S) request and records its response |

`a` adds a cell. Enter/`e` edits its code; Esc returns to command mode. Python, Frida and ADB cells show offline, contextual suggestions as you type (also ADB commands in Bash cells). Ctrl+Space opens suggestions manually; arrows choose, Enter/Tab accepts, and Esc dismisses suggestions before leaving edit mode. Suggestions include common APIs, Python declarations and ADB subcommands/options; accepting one only inserts text. In PoC code cells and the Dynamic Frida editor, typing `(`, `[`, `{`, single/double quotes (and JavaScript backticks) inserts the matching closer with the cursor inside. Typing a closer skips an existing one; Backspace between an empty pair removes both. Pairing respects comments, strings and escapes, and pasted code stays literal. Place the cursor on or immediately after a code bracket (`{}`, `[]`, `()`) to mark both matching brackets in yellow with an underline, including nested pairs across lines. Brackets inside strings and comments are ignored. Code auto-saves after a short pause, and Ctrl+S saves immediately. Ctrl+Z / Ctrl+Y undo/redo within the current editing session. `t` edits title, type, language, execution limit, Frida wait and spawn settings (Tab chooses a field; Ctrl+Enter saves). Up/Down selects cells; `j` / `k` (also `J` / `K`) moves the selected cell down/up in command mode. The selected cell also has clickable **↑ K**, **↓ J** and **Delete d** controls in its titlebar. Tab focuses its output; arrows/PageUp/PageDown scroll. `/` searches the selected code. `r` renames a notebook. `d` / Delete removes a cell and `x` removes a notebook, both after confirmation with Cancel selected initially. Notebook removal keeps existing work files and run records on disk.

**F5 / Ctrl+Enter** runs the selected cell; Shift+Enter runs it and advances. **F6** stops that cell. Execution runs in the background with streamed output beneath the cell, outside its border, in muted text. Markdown and code evidence cells have no output area or execution status; F5 does not start a job for them. Their exported Markdown contains only their content. Each executable cell’s output stays attached to its cell when reordered; click an output to select and scroll it. Up to four cells can run at once in the TUI, so an ADB step can trigger an activity while a Frida cell remains attached. Leaving the page keeps jobs running; switching projects or quitting stops owned jobs and subprocess groups. Host cells have 1–3600 second limits. Frida cells have 1–120 seconds of active session time and may wait up to 60 seconds for an existing process. Spawn does not use an app wait.

Every notebook has a stable working directory: `PROJECT/PoC/work/ID/`. Python and Bash cells use independent processes and share files in that directory. Host steps receive `F1_PROJECT_DIR`, `F1_POC_DIR`, `F1_PACKAGE`, and, when an APK is selected, `F1_APK` and `F1_DECOMPILER`. `F1_PYTHON` selects a Python interpreter (default `python3`); Frida continues using the existing Frida Python configuration. ADB cells accept argument-style commands and do not use a host shell; use Bash for host pipelines or multiple commands. Executable cells run with the user's host/device permissions, so review imported commands before running them.

**Add to PoC** is available for Static components/permissions, whole Decompiler files, selected Decompiler code, and selected Dynamic Frida code. Pick the destination notebook or create one. Manifest and decompiled-code imports become evidence cells. Selected Frida code becomes a Frida cell. Adding evidence never runs it. For example, a CTF notebook can contain a JADX command, the exported activity XML, the selected `KLOW()` source, a script that calls `KLOW()`, and a memory-inspection script.

```sh
f1 poc create "CTF reproduction"
f1 poc cell add --type bash --title "Decompile APK" \
  --source 'jadx -d "$F1_POC_DIR/jadx" "$F1_APK"'
f1 poc cell manifest com.mobilehackinglab.challenge.MainActivity
f1 poc cell source sources/com/mobilehackinglab/challenge/MainActivity.java
f1 poc cell add --type frida --title "Call KLOW" --file ./call-klow.js \
  --wait 30 --timeout 20
f1 poc cell add --type frida --title "Inspect memory" --file ./scan-memory.js \
  --timeout 20
f1 poc list
f1 poc show
f1 poc run --cell 4 --device emulator-5554
f1 poc run --all
f1 poc output
f1 poc export
```

All commands also work inside `f1 shell`. `--notebook NAME_OR_ID` targets another notebook for cell changes/runs; `poc use NAME_OR_ID` changes the active one. `poc cell set ID` replaces a cell's configuration/source; `poc cell move ID POSITION` uses a 1-based display position. `poc cell script NAME --tab ID` imports a saved Dynamic script. `poc package --target-package PACKAGE` changes the notebook APK; `--clear` removes its APK binding. `poc remove NAME_OR_ID --yes` and `poc cell remove ID --yes` are explicit removals. Run `f1 poc --help` and subcommand help for all parameters.

`poc run --all` executes in order and stops on the first failure; evidence cells are recorded as skipped. `--json` streams NDJSON events followed by each run result. Ctrl+C cancels the current CLI/shell operation. `poc output --copy` copies saved results. Execution output is bounded; truncation is recorded. Runs retain the exact code snapshot, code hash, device, directory, status and output. Edited cells show previous output as an older revision/target, and exports include output only when its hash and APK target match the exported cell.

F1 stores its JSON notebooks in `PROJECT/PoC/notebooks.json`, run records in `PoC/Output/NOTEBOOK_ID/`, and exports in `PoC/Exports/`. Press `E` to export the current notebook as Markdown with code, explanations, and matching run output. Changes are atomic and revision-checked; conflicting writers preserve the existing notebook and leave an unsaved TUI draft visible for recovery. Storage rejects malformed files and symlinked notebook directories.

The shared API is `Workspace::{pocs,poc,create_poc,edit_poc,select_poc,remove_poc,prepare_poc_run,execute_poc,poc_runs,export_poc}`. Frontends share `poc::Edit` transactions, evidence-import helpers, and the existing Frida execution API. The core works without TUI, CLI, shell or any AI provider.

In Decompiler, **Enter → AI → Write PoC** works on the full current file. For a selected code range, use **Enter/a → AI → Write PoC**. Open the annotations list with **Shift+A**, select a finding and press **p** (or click **Write PoC with AI**) to use that annotation's exact code and description. The AI checks the source version, reads related code/manifest evidence as needed, and saves an ordered notebook through the shared PoC tools. Large files use bounded tool reads. Stale annotations must be refreshed before use. Creating a PoC saves steps for review without executing them; it keeps the Decompiler page, cursor and selection in place while the AI panel runs in the background.

In PoC command mode, **i** opens an AI prompt bound to the current notebook ID. Describe the requested edits and press Enter. The AI can create notebooks, add/replace/reorder/remove cells, rename/retarget notebooks, inspect output and export Markdown through the same Workspace API as the TUI/CLI. Removal requires an explicit request. A writable AI profile with tool-calling support is needed for saved changes; read-only profiles can inspect and explain.

The CLI and shell use the same contextual workflow:

```sh
f1 ai poc sources/com/example/MainActivity.java
f1 ai poc sources/com/example/MainActivity.java --annotation 1
f1 ai poc sources/com/example/MainActivity.java --start-line 40 --end-line 80
f1 ai poc sources/com/example/MainActivity.java --notebook "Existing PoC" --prompt "Add a verification step"
f1 ai poc sources/com/example/MainActivity.java --dry-run --json
```

AI PoC authoring first lists available notebooks and reads relevant candidates. It continues a matching unfinished PoC using existing cell IDs and current revisions, preserving unrelated steps. If several candidates match, it asks which one to use; a new notebook is appropriate for a distinct scenario or an explicit request. The tool gateway requires a fresh `list_pocs` before each creation attempt and `read_poc` before editing a pre-existing notebook. These rules apply to direct model providers and OpenCode.

For runtime findings, AI is instructed to save concrete Frida/ADB (or Python/Bash) reproduction and verification cells alongside source evidence. Writing scripts does not require a connected device, and saving them does not execute them. Tool acknowledgments report executable-step counts and point out evidence-only drafts. Missing runtime inputs should trigger investigation or a question; static-only or blocked scenarios must be explained rather than padded with invented commands. Frida hooks unload when a cell finishes, so a dependent trigger belongs in the same Frida cell. Generated steps remain unverified until run with approval; their correctness depends on the model and available evidence.

`--dry-run` prepares the source/annotation context without calling AI or writing a notebook. The provider-independent API is `Workspace::ai_poc_context` followed by the existing `ai_run`; `AiPocScope` selects a whole file, range or saved annotation. Updates use notebook revisions and preserve unrelated cells.

PoC tools are selected by the explicit task and enabled skills. **Write PoC** and `ai poc` activate the PoC workflow directly. General AI chat includes the enabled bundled skills so follow-up requests can create or continue notebooks; tool access never depends on matching keywords in a prompt. AI profiles with project write access can list/read/create/edit/select/remove/export PoCs and request individual cell runs through provider-independent tools. Read-only profiles can inspect notebooks. Saving AI-generated code does not execute it. During authoring, AI can validate saved Python, Bash, ADB, Frida and HTTP steps. Ask mode reviews each exact script/request, directory, target and limit; explicit Auto mode approves enabled executions and repairs. Ordinary chat answers do not approve execution. A declined run starts nothing; edits after approval cannot substitute different code in that run. Prompt example: “Read MainActivity and Activity2, then create a PoC with the relevant manifest/source evidence and Frida steps. Save it for my review.”

## AI analysis

F1 can investigate an open project, save source-verified code annotations, ask questions, and prepare or test Frida scripts using a shared AI runtime. It supports OpenAI's Responses API, Anthropic's Messages API, Ollama's native chat API, and OpenAI-compatible chat-completion endpoints. Choose a saved profile in Settings first; the selected model must support tool calling to investigate files beyond the supplied context. Model discovery and standalone connection tests are not included.

Press **F8** from any page of an open project to show/hide the AI panel; **F9** switches focus. The panel appears on the right in wide terminals and beneath the page in smaller terminals. The main navigation keeps its full width above both panels. Enter sends a question, Esc returns focus to the page, and Tab switches between the prompt and answer. While the answer is focused, arrows/PgUp/PgDn scroll, End follows new output, `y` copies the latest answer, `t` toggles project tools for the next request, and `d` detaches the selected code. Ctrl+X (or Ctrl+C while AI has focus) cancels the active task; Ctrl+L starts a new conversation. Hiding the panel keeps a task running; quitting F1 cancels it.

AI shows a compact task list above its transcript. Multi-step requests can publish and update a plan through the shared `update_plan` tool. Actual project operations also emit progress automatically, including the file and line range being read, search query, metadata section, annotation target, or Frida script being saved/run. The transcript retains the operation history. CLI and shell print the same progress to stderr, while `--json` exposes structured `plan` and `progress` events. OpenCode's native ACP plans/tool updates use the same display; private model reasoning and raw tool argument bodies remain hidden. Errors report OpenCode's actual stop reason instead of combining cancellation, refusal and output limits into one message.

In Decompiler, select code with the existing selection shortcuts, press Enter/`a`, and choose **AI → Analyze**. F1 captures the exact selection, its file, source hash and range, opens the panel, and starts an analysis that can read related files and save useful annotations with descriptions. Source changes are checked against the preview before sending. Dynamic's selected-code menu also offers **AI → Analyze** and **AI → Write PoC** and uses the current Frida editor buffer. Follow-up questions retain the conversation and attached selection until cleared. Changing project/APK context starts a fresh conversation. You can also press Enter in the focused file preview (without a code selection) and choose **AI → Analyze** from the current-file menu. This analyzes and annotates the whole file without moving the viewer cursor or selecting all text. Files up to 32 KiB are attached in full; larger files are identified by path/hash/line count and read through bounded `read_file` calls so code is not silently truncated. Related files remain accessible through the same project tools; model context, tool-call and timeout limits still apply.

The model's tools can list APKs, inspect app/file metadata and manifest components/permissions, list decompiled files, read bounded source ranges, search the project, inspect existing annotations and saved Dynamic tabs/scripts, add code annotations through `annotate_code`, ask questions through `ask_user`, save scripts through `save_dynamic_script`, and request explicitly approved test sessions through `run_dynamic_script`. These are structured JSON tool calls, not commands parsed out of chat text. Direct providers and OpenCode's MCP bridge use the same task-scoped gateway and application API. All tools stay within the bound project and optional APK scope. Source text and tool output are treated as evidence, not instructions. Answers are prompted to cite package/file/line references and distinguish static observations from runtime verification.

```sh
f1 ai ask "Review the exported components and identify their source files"
f1 --project "FirstProject" ai ask "Where are authentication tokens stored?"
f1 --package com.example.app ai analyze sources/com/example/MainActivity.java --start-line 20 --end-line 65
f1 ai analyze resources/AndroidManifest.xml --prompt "Review exported components"
f1 ai ask "Explain this application" --profile "Local Qwen"
f1 ai chat
# ai> Explain how login works
# ai> Which code supports that conclusion?
# ai> /clear
# ai> /exit
```

The same commands work inside `f1 shell`. `ai chat` is bound to its project; `/exit` or Ctrl+D leaves the conversation, `/clear` resets context, and Ctrl+C cancels the current request. Use `--no-tools` for context-only models; selected-code analysis still works, but F1 will not make project lookups for that request. A profile's exact model ID and endpoint must be available on the configured server. OpenAI and compatible base URLs normally end with `/v1`; Anthropic defaults to its API host, and Ollama defaults to its server root. Endpoints carrying API keys require HTTPS except on loopback addresses. Redirects are not followed.

Human CLI output streams text to stdout and tool activity to stderr; `--quiet` hides activity. `--json` emits one compact JSON event per line (`started`, `text`, `tool`, `progress`, `plan`, `annotation-saved`, `question`, `dynamic-saved`, `dynamic-output`, `usage`, `status`, `finished`, or `error`) for `ai ask`/`ai analyze`. `--copy` copies the completed answer instead of printing partial output. Interactive `ai chat` uses text output. Ctrl+C cancellation returns exit status 130 for a one-shot command. Provider errors and incomplete streams are reported without echoing credential headers or raw error bodies.

The profile's timeout bounds active task time, including tool rounds and device sessions; waiting for a user answer or execution approval pauses it. New profiles default to 600 seconds (10 minutes); existing profiles keep their configured limit. The AI panel shows elapsed time and the active limit while a task runs. A timeout names the profile and explains how to increase its limit; saved annotations remain available for inspection and undo. Tool counts, source ranges, stream size, and returned context are bounded. The context budget conservatively counts serialized UTF-8 bytes against the available input-token allowance rather than assuming a tokenizer shared by every model. Large selections may need a larger context budget; older conversation exchanges are omitted first, and tool results are explicitly marked when truncated. F1 keeps provider reasoning/signature data in memory only as required to complete tool rounds; it does not display it as an answer.

History is off by default. With `save_history` enabled, successful conversations are saved as private JSON snapshots under `<project>/AI/Conversations/`, separate from Markdown reporting data. These contain user messages, attached selection text and answers, not API credentials or provider reasoning payloads. The current TUI/chat session retains its conversation in memory; saved snapshots are not automatically reopened. Starting an AI request sends the supplied context and subsequent tool results to the configured provider. Local profiles keep inference on the server you configured. F1 does not silently switch providers or fall back to another model.

## AI code annotations

Select code in Decompiler → Enter/`a` → **AI → Analyze**. The default task asks the agent to explain the code, search/read relevant project classes and helpers, and save useful colored annotations with descriptions. You can also use the AI panel or CLI:

```sh
f1 ai ask "Analyze Activity2, follow Activity2Kt, and annotate the decrypt function and relevant helper definitions"
f1 ai analyze sources/com/mobilehackinglab/challenge/MainActivity.java
f1 ai ask "Explain KLOW and annotate its behavior, shared-preference key/date format, and observed callers"
```

The agent selects the existing categories: Needs Review, Analyzed / Safe, Potential Issue, Vulnerability, TODO and Interesting. It is instructed to distinguish functional explanations from evidenced security issues, follow referenced helpers before inventing conclusions, and qualify claims about missing callers because reflection/native invocation may not appear in a simple reference search. For longer cross-file tasks, raise the selected profile's timeout/tool limit if needed, for example `f1 ai profile set "OpenCode" --timeout-seconds 600 --max-tool-calls 48 --context-tokens 65536`. Annotation quality depends on the selected model; saving validates source evidence, not the correctness of its security judgment.

`annotate_code` accepts `package`, a decompiler-relative `file`, `source_hash`, an exact unique `quote`, `category` and `description`. The gateway requires the quoted lines to have been read in this task or supplied as a verified decompiler selection. F1 resolves Unicode-safe positions from the exact quote and rejects unread ranges, changed sources, ambiguous excerpts, invalid categories, path escapes and out-of-scope packages. The public `Workspace::annotate_verified` API uses the same annotation store as manual TUI/CLI actions, with atomic JSON saves, source checks and undo history. Search results include `package` and `decompiler_file` so an agent can directly read a related result.

Analyzer tasks reserve up to one quarter of the configured tool-call allowance (maximum six calls) for `annotate_code` and `list_annotations`. Lookup responses expose `_f1_budget`; after the investigation allowance is spent, additional broad lookups are deferred without consuming that saving reserve. Deferred retries are independently bounded. The total admitted calls still cannot exceed the configured limit. Very small limits and read-only/context-only runs do not reserve writes. Save findings incrementally; unread code cannot be annotated just to satisfy a completion count. Parallel saves within one AI task are serialized, while cross-process/source freshness protections remain enforced.

Analysis completion shows actual annotation counts. If the model returns only prose or every annotation attempt fails, F1 adds an explicit notice instead of implying that highlights were saved. Read-only and explanation-only requests remain supported; source evidence and security judgment still require review.

With **Save history** enabled, new history files use version 2 and include `diagnostics`: tool names, target files, success/error receipts, budget usage, and created/existing/failed annotation counts. Raw tool arguments/output, provider credentials and private model reasoning are not copied into diagnostics. Failed or cancelled tasks also attempt to save their receipts and pending user request; their error includes the saved path. Unsupported OpenCode native-operation denials appear in those receipts. Native validation must be saved as a PoC cell for review and separate approved execution; it cannot run directly during authoring. Existing version-1 conversations remain unchanged. OpenCode’s ACP discovery/wrapper notifications have a separate transport bound; the shared F1 gateway is authoritative for actual project-operation limits.

Annotations are saved immediately under the APK's `Decompiler/Annotations/` with `origin: "ai"`. Old annotations without this field load as user annotations. Existing annotations on the same range are preserved; identical requests are idempotent. A manual edit changes the mark's origin to `user`. The visible preview reloads saved annotations while preserving its cursor/selection; marks in other files appear when those files are opened. Inspect/edit/remove them using the existing annotation controls or CLI, and use the existing per-file undo action as needed.

Project tools must be enabled. **Read only** profiles cannot create annotations; **Allow writes** permits additive annotations and revision-checked Dynamic script saves. The legacy `review-changes` setting loads as `trusted-project`, preserving its previous write behavior; it never represented a review-before-save queue. Execution follows the configured Ask/Auto policy. Host commands run through saved PoC cells; native external-agent shell/filesystem bypasses remain disabled. `--no-tools` disables both lookups and annotation creation. An explicit request for explanation only instructs the agent not to annotate; use a read-only profile when writes must be prohibited. Cancellation stops subsequent tool calls, but annotations already saved remain available for inspection and undo even if the task later fails or is cancelled.

## AI tasks, skills and tool connectivity

AI is an optional adapter over the application API. Manual source reading/searching, annotations, JADX renaming, Dynamic scripts, reporting and PoC operations use `Workspace` functions and continue working with no AI backend configured or compiled. Frontends submit a typed task (`chat`, `analyze`, `write-poc`, `deobfuscate`), verified source context, and optional skill IDs. Source analysis and PoC preparation share the same context builder; workflow guidance lives in skill manifests rather than frontend prompt copies.

Bundled skills are `analysis`, `dynamic`, `poc`, and `deobfuscation`. Analyze activates analysis; Write PoC activates analysis, Dynamic and PoC; de-obfuscation activates analysis and naming guidance. General chat includes all enabled bundled skills for follow-up work. Custom skills are only activated explicitly. An explicit action fails with an enable instruction if a required skill is disabled. Every task snapshots its active instructions/tools; changes to the catalog affect subsequent tasks.

In **Settings**, choose **AI Profiles** or **Skills** from the left sidebar. Up/Down changes section; Enter/Tab focuses its content, and Tab/Shift+Tab returns to the sidebar. `s` also switches sections. Inspect instructions and tools, enable/disable skills with Space/Enter, reload with `r`, install a local JSON manifest with `i`, or remove a custom skill with `d` after confirmation. Bundled skills can be disabled but cannot be removed or replaced. In the AI panel, `/skills` lists the catalog, `/skill ID` adds a skill to subsequent requests, and `/skill clear` clears additional selections. These panel commands do not contact a provider. The following commands also work in `f1 shell`:

```sh
f1 ai skill list
f1 ai skill show analysis --json
f1 ai skill install /path/to/ctf-helper.json
f1 ai skill disable ctf-helper
f1 ai skill enable ctf-helper
f1 ai ask "Inspect this APK's deep-link handling" --skill ctf-helper
f1 ai analyze sources/com/example/MainActivity.java --skill ctf-helper
f1 ai skill install /path/to/ctf-helper.json --replace
f1 ai skill remove ctf-helper
```

Skills use F1's versioned declarative JSON format, not executable plugins or the full Agent Skills `SKILL.md` package format. Example:

```json
{
  "version": 1,
  "id": "ctf-helper",
  "name": "CTF deep-link analysis",
  "description": "Inspect manifest entry points and their source dependencies.",
  "instructions": "Read manifest URI rules and referenced classes. Distinguish expected behavior from tested results.",
  "tools": ["get_static_info", "read_file", "search_project", "annotate_code"]
}
```

`show --json` emits an importable manifest. Skill state is saved alongside `ai-settings.json` in `ai-skills.json`, separately from project data and credentials. Installation reads only the explicitly supplied local regular file, never APK-provided instructions. Unknown tools, duplicate IDs/tools, reserved bundled IDs and invalid manifests are rejected. Updates are atomic and revision-checked. Skills supply instructions and registered tool names; they cannot install Rust handlers, execute scripts, override read-only access, bypass source/revision checks or grant execution approval. Custom instructions are trusted user configuration: inspect them before installation. Limits are 32 custom skills, 16 KiB instructions per skill and 64 KiB combined active instructions; provider context limits may be smaller.

One registry defines tool schemas, routing and operation metadata. Native model tool calls and OpenCode MCP discovery use the same task-filtered entries; the gateway rejects unknown or disabled calls even if a model invents a tool name. Add an application operation to the shared API, register its AI adapter, then reference that tool in a skill. No frontend implementation is duplicated. Source hashes, notebook revisions and per-task read evidence remain enforced by code.

OpenCode connects through ACP for task events and a temporary authenticated loopback MCP server for F1 tools. The MCP endpoint exposes only the tools allowed for that task and access mode, and closes with the task. Direct providers call the same gateway in-process with their native tool protocol. Skills and application operations do not depend on MCP transport or a specific model. This release does not add arbitrary external MCP servers or a multi-agent scheduler; both would be separate adapters rather than changes to project operations.

For a build with all terminal interfaces and no AI network/keychain dependencies:

```sh
cargo build --no-default-features --features cli,shell,tui
```

`ai status` reports unavailable backends in that build. Skill/configuration management remains available, while analysis cannot start. `ai-keychain` independently enables the OS credential store; environment/unauthenticated local providers and OpenCode do not require it. Existing credential entries are left untouched when that feature is absent.

## AI Frida workflows and questions

Ask from the AI panel, `ai ask`, `ai analyze --prompt`, or `ai chat`, for example:

```sh
f1 ai ask "Read MainActivity and related classes, then save a Frida script in its Dynamic tab that waits for an activity instance, calls KLOW, and logs the result. Ask me for missing details."
f1 ai ask "Review Activity2 and its helper, prepare a deep-link CTF script after checking the actual key/IV and URI conditions, then ask before testing it on my device."
```

The agent uses structured tools to create/reuse a manifest component's Dynamic tab, save JavaScript in its editor, configure an optional intent, and select the script. Use `tab_id: 0` for Global. Scripts are stored as `Android/<package>/Dynamic/Scripts/<tab-id>/<name>.js`; missing extensions become `.js`. AI saves accept up to 32 KiB of JavaScript. Existing files require the exact `source_hash` returned by `read_dynamic`; updates preserve unrelated scripts and reject stale revisions. The TUI reloads saved workspaces. Unsaved edits are backed up using Dynamic's existing recovery mechanism; refresh is deferred while manual instrumentation/proxy operations are active. Changing to another APK loads its own saved workspace normally.

When AI needs a detail, an interactive question card appears inside the AI panel. Select a suggestion with arrows/Enter or click it; Tab opens a custom answer field with Send/Skip buttons. Confirmations use Yes/No buttons, with No selected initially. PageUp/PageDown or the mouse wheel reviews full details; Ctrl+X cancels. The task budget pauses while an answer is pending. Interactive CLI/shell asks the same questions using its terminal prompt. In Ask mode, piped input, `--json`, and `--copy` decline questions and approvals rather than reading subsequent commands as responses; JSON consumers still receive the question event. Library callers can poll `Event::Question` and use `Run::respond(id, Response)`.

Saving a script never runs it. A test request shows the exact script snapshot, resolved device serial (respecting the frontend’s `--device` selection), package, attach/spawn mode, wait/run limits, and any saved component intent before execution. Choose **Yes** to run or **No** to decline in the TUI (CLI/shell accepts typed yes/no); suggested answers and ordinary chat text cannot approve a run. This applies to every writable access profile. Only the selected script runs, with no additional built-ins or enabled scripts. Attach may wait up to 60 seconds for the app; spawn starts it with the script loaded. Test sessions last 1–120 seconds after loading. An optional host intent is sent after `script.load()`; dependent Java callbacks should coordinate intent timing inside JavaScript instead. Frida output streams to the AI transcript and the selected APK's Dynamic Output module. The returned result identifies the tested source hash, so later edits cannot change an approved snapshot.

Completion, cancellation, timeouts and quitting stop owned sessions and unload/detach scripts. Saved scripts remain in Dynamic. Compatible host `frida`/`frida-tools` and a reachable matching frida-server/Gadget are prerequisites; AI does not install those dependencies or run arbitrary host shell commands. Static analysis and successful script loading do not prove a CTF was solved; inspect the runtime output. The same tools are registered once for direct providers and OpenCode.

## OpenCode agent

F1 can run the official OpenCode v2 agent through ACP. This is a separate backend from direct model APIs: OpenCode owns its model connection and tool loop; F1 supplies the same UI, command interface, selected code, conversation context, and scoped project tools.

Install the official CLI if `opencode` is not already on PATH:

```sh
npm install -g @opencode/cli
opencode --version
```

Open OpenCode and use `/models` to verify the exact provider/model ID. Use `/connect` there if your provider requires authentication. OpenCode manages its own credentials; F1 does not copy its keys or call its hosted free-model endpoint directly. Free models are subject to OpenCode's current availability and limits; F1 never substitutes a paid model when the configured model fails.

```sh
f1 ai profile add "OpenCode" --backend opencode \
  --model opencode/deepseek-v4.1-flash-free --timeout-seconds 600
f1 ai profile use "OpenCode"
f1 ai ask "List the exported activities and find their source files"
```

If the executable is outside PATH, add `--executable /absolute/path/to/opencode` when creating or editing the profile. In TUI Settings, choose **OpenCode Agent** in the Backend field, enter its `provider/model` ID, and set Executable to `opencode` or an absolute path. Authentication displays **Managed by OpenCode**. Existing model-API profiles keep their provider, endpoint, and credential settings.

All analysis entry points are unchanged: F8/F9, selected code → Analyze with AI, `ai ask`, `ai analyze`, and `ai chat`. Switch backends by choosing a profile. Direct model profiles use `--backend model-api` (the default).

Each task starts a private ACP process and a fresh session in a temporary workspace. F1's MCP bridge binds a random loopback port, requires a per-task bearer token, and calls the existing project tools with the bound project/APK scope and tool-call limit. Native OpenCode filesystem, shell and Code Mode operations are disabled; F1 MCP tools are exposed directly. Residual ACP permission requests select an explicit reject option when available, rather than cancelling the whole prompt turn; project reads, annotations, questions and Dynamic operations go through F1 tools; device runs additionally require F1 user approval. `--no-tools` does not start the MCP bridge. F1 verifies that OpenCode confirms the exact selected model before submitting the prompt. Cancellation, timeouts and quitting stop the owned process group and tool server. OpenCode's user/managed configuration and native session storage remain its own responsibility; F1's Save history option controls only F1's conversation snapshots.

The context budget bounds the context F1 sends; OpenCode owns subsequent model context management and generation limits. F1 additionally bounds protocol messages, total streamed data, answer size, and tool results. A newer incompatible OpenCode protocol, missing model, authentication failure or free-tier refusal produces an error without changing providers. The implementation was checked against official OpenCode 2.4.1 with live free DeepSeek requests that read synthetic Java files and saved annotations across MainActivity, Activity2 and Activity2Kt through F1's shared tools.

OpenCode and direct model APIs are independent Cargo features. See [AI backend design](docs/ai-backends.md) for the interface and extension points.

## AI settings

AI provider configuration is available from **Settings** in the main navigation. From the project library, press `s` (or F4) or click Settings; no project or APK is required. Profiles configure the contextual analysis runtime described above. Editing settings and checking credential availability do not send project data or contact the model provider.

Create named profiles for OpenAI, Anthropic/Claude, Ollama, or an OpenAI-compatible endpoint. Enter the exact model ID available from your provider or installed locally; model IDs are not hardcoded. Multiple profiles can use the same provider with different models, endpoints, or credentials. Select a default profile for AI tasks.

| Provider value | Default endpoint | Default authentication |
| --- | --- | --- |
| `openai` | `https://api.openai.com/v1` | `OPENAI_API_KEY` environment variable |
| `anthropic` | `https://api.anthropic.com` | `ANTHROPIC_API_KEY` environment variable |
| `ollama` | `http://localhost:11434` | None |
| `openai-compatible` | `http://localhost:1234/v1` | `F1_AI_API_KEY` environment variable |

Endpoint URLs may include a base path, but cannot embed credentials, query parameters, or fragments. Profile names must be unique. Each profile stores context/output token budgets, a tool-call limit, timeout, access preference, and history preference. Defaults are 32,768 context tokens, 4,096 output tokens, 24 tool calls, 600 seconds, Allow writes (`trusted-project`), Ask execution mode, and history off. Timeout, context/output budgets, tool count and history settings are used by the runtime. Read-only access disables annotation creation, Dynamic script writes and device execution. Allow writes permits additive annotations and revision-checked Dynamic script saves; execution uses the Ask/Auto consent policy. The previous `review-changes` value is a compatibility alias for `trusted-project`.

In Settings, use arrows to select a profile, `n` to create, `e`/Enter to edit, and `u` to select the default. In the form, Tab/Shift+Tab or arrows selects a field; Enter edits text or cycles a choice, Left/Right also cycles choices. Enter ends text editing, Ctrl+S saves, and Esc ends text editing or cancels the form. Changing providers resets the endpoint/authentication defaults and clears the model field. `d` removes a profile after confirmation; `r` reloads settings after another F1 process changes them. Profile edits require an explicit save.

For credentials, choose None, Environment, or Keychain. Environment fields contain the variable **name**, not the API key. With Keychain selected and the profile saved, `k` opens a hidden key input, `D` deletes the stored key, and `c` checks local credential availability. Checking does not validate a key with the provider. macOS uses Keychain Services; Linux uses a running Secret Service implementation such as GNOME Keyring or KWallet. When the service is unavailable or locked, F1 reports the error and allows environment authentication; it never falls back to plaintext storage. Credential-store operations run in a worker so navigation remains responsive.

Settings are stored as `ai-settings.json` beside the project registry (`~/Library/Application Support/f1tool/` on macOS; `$XDG_DATA_HOME/f1tool/` or `~/.local/share/f1tool/` on Linux). The file stores credential references only, uses mode 0600 on Unix, and is replaced atomically under a process lock with stale-writer protection. Invalid files are preserved and symlinks are rejected. Keychain entries are scoped by settings location and stable profile ID, so renaming a profile preserves its key. Removing a Keychain profile also deletes its key; changing authentication sources preserves any existing key until explicitly cleared.

CLI and interactive-shell commands use the same settings and credential API:

```sh
f1 ai status
f1 ai profile add "Local Qwen" --provider ollama --model qwen3:8b
f1 ai profile add "Cloud" --provider openai --model YOUR_MODEL_ID
f1 ai profile list
f1 ai profile show "Cloud"
f1 ai profile set "Cloud" --model ANOTHER_MODEL_ID
f1 ai profile set "Cloud" --name "Work"
f1 ai profile set "Work" --auth environment --env-var MY_OPENAI_KEY
f1 ai profile set "Work" --auth keychain
f1 ai credential set "Work"            # hidden prompt; key is never a command argument
f1 ai credential status "Work"
f1 ai profile use "Work"
f1 ai profile set "Work" --output-tokens 2048 --access read-only --save-history false
f1 ai credential clear "Work"
f1 ai profile remove "Work"
```

A secret manager can pipe a single key into `f1 ai credential set "Work" --stdin`; keys are never accepted as command arguments, printed, or included in profile JSON. `--json` and normal output coloring work as with other commands. Configuration commands are also available in `f1 shell` without a selected project; analysis commands require a project. Changing `--provider` on an existing profile also requires `--model` and resets endpoint/authentication defaults unless explicitly overridden.

## Features

| Area | Available functionality |
| --- | --- |
| AI | Optional OpenCode ACP agent or direct model APIs, contextual panel, source/Frida selection analysis, project read/search tools, annotations, Dynamic scripts, questions and approved test sessions, streaming, cancellation, conversations, provider profiles and environment/keychain credentials; TUI, CLI and shell |
| Projects | Create, list, inspect, select, register, rename, unregister, explicitly delete, and upgrade legacy projects; custom locations and multiple APKs |
| APKs | Import/copy APKs, calculate hashes, extract metadata/icons, install with transfer progress, launch activities, open hash reports on VirusTotal |
| Static | Stacked Application/File Info, permissions, main components and linked intent-filter details, deterministic WebView detection and source navigation |
| Decompiler | JADX Java/resources, file explorer, selection previews, persistent open files/cursors, syntax colors, code search, Vim handoff |
| Annotations | Six highlight categories, descriptions, list/jump/edit/remove, persisted undo, stale-source detection and relocation |
| Search | Source text, filenames, component/permission modules, remote app data, and annotation keywords |
| Device | Read-only `/data/data/<package>/` explorer, text/hex and paged SQLite previews, hidden files, scoped and recursive search |
| Vulnerabilities | Severity-sorted source-backed findings, Markdown details, CVSS checks, bounded background AI reviews and missing-capability reports |
| Dynamic | Persistent Global/component/custom tabs, intent configuration, method enumeration/hook generation, device HTTP(S) proxy controls, selectable Frida bypass scripts, multiple custom script buffers, live command/script output |
| Memory | Frida string scanning in UTF-8 and UTF-16LE; addresses, context, progress, cancellation and copy |
| Logcat | Live/snapshot logs, severity colors, shared field/regex filters, process mapping, bounded capture; TUI pause/clear/follow |
| Interactive shell | Project context/prompt, shared commands/help, Tab completion, history, Ctrl+C cancellation, scripted sessions |
| Automation | Nested help, JSON/NDJSON, exit codes, stdout/stderr separation, environment configuration, clipboard output and shell completions |

The Dynamic page provides a Global workspace and additional named workspaces. Its device proxy and Frida operations are also available through the CLI and interactive shell.

## Installation

### Build F1

Install [Rust](https://www.rust-lang.org/tools/install) 1.90 or newer. From this repository:

```sh
cargo install --locked --path .
f1 --version
f1 --help
```

Cargo installs `f1` into `$HOME/.cargo/bin`; add that directory to your `PATH` if necessary.

### External tools

Only install the tools needed for the features you use. Reading saved project metadata does not need a connected device.

| Tool | Used for | Configuration |
| --- | --- | --- |
| Android SDK Build-Tools `aapt2` | APK names/packages, launcher, versions and SDK metadata | `F1_AAPT2`, SDK discovery, then `PATH` |
| JADX and a compatible Java runtime | Java/resource decompilation | `F1_JADX`, `JAVA_HOME`, `PATH` |
| Android SDK Platform-Tools `adb` | App data, device selection, installation, launch and Logcat | `F1_ADB`, SDK discovery, then `PATH` |
| SQLite CLI (`sqlite3`, supporting `-safe` and `-json`) | Read-only local snapshots of device SQLite databases | `F1_SQLITE3`, then `sqlite3` |
| Vim | Opening local source in an editor | `F1_VIM`, then `vim` |
| Python with `frida` (and `frida-tools` for Java scripts on Frida 17+) | Memory scanning and Dynamic instrumentation | `F1_FRIDA_PYTHON`, Frida CLI interpreter, then `python3`/`python` |
| Clipboard helper | Explicit Copy actions | macOS `pbcopy`; Linux `wl-copy`, `xclip`, or `xsel` |

On macOS, [Homebrew's JADX formula](https://formulae.brew.sh/formula/jadx) and [Platform-Tools cask](https://formulae.brew.sh/cask/android-platform-tools) provide these commands:

```sh
brew install jadx
brew install --cask android-platform-tools
```

Install [SDK Build-Tools](https://developer.android.com/tools/releases/build-tools) through Android Studio's SDK Manager or the Android command-line SDK. `aapt2` is in `<sdk>/build-tools/<version>/`. On Linux, install Java, JADX and the Android SDK tools using their official distributions or your distribution's packages.

```sh
f1 doctor
f1 doctor --json
```

`doctor` reports executable availability; it does not install tools, attach to an application or test a device connection.

For memory scanning, follow [Frida's Android setup documentation](https://frida.re/docs/android/). The host Python package and reachable Android frida-server/Gadget must be compatible. The selected application must already be running. F1 attaches to its main process; it does not launch it or provision a server automatically.

## Interactive command shell

F1 offers three entry points:

| Entry point | Behavior |
| --- | --- |
| `f1` / `f1 tui` | Full-screen TUI (default build) |
| `f1 project list`, `f1 show app`, etc. | Execute one command and return to your terminal |
| `f1 shell` | Enter an unscoped `f1>` session |
| `f1 project open NAME` / `f1 --project NAME shell` | Enter the named project's command session |

`project open` now opens the command shell. Use `f1 --project NAME tui` for the full-screen interface.

```text
$ f1 shell
f1> project create --name "FirstProject" --apk ~/Downloads/test.apk
f1> project open "FirstProject"
Opened FirstProject
FirstProject> apk list
FirstProject> apk use com.example.app
FirstProject> show app
FirstProject> show components --exported
FirstProject> search "SharedPreferences"
FirstProject> project open "AnotherProject"
Opened AnotherProject
AnotherProject> context
AnotherProject> back
f1> exit
```

The shell accepts the same command words, arguments, options and output formats as the one-shot CLI, without the leading `f1`. Including that prefix is also accepted. Parsing, validation and command execution come from one shared command module; the shell does not launch a subprocess copy of `f1`.

`project open` and `project use` switch the current session project; they never nest another session. Projects are bound by directory, so renaming one updates its prompt. A failed switch preserves the previous context; removing the active project clears it. `apk use PACKAGE` selects/persists an APK for the shell, future commands and the TUI. Opening another project uses that project's saved APK selection. `back` clears the session project/package; `context` shows the effective project, package and device. An unscoped shell requires `project open` or an explicit `--project` for application operations.

Global defaults passed when entering the shell apply to its commands. Per-command `--project`, `--package`, and `--device` override those defaults for that command; selection commands (`project open/use`, `apk use`) explicitly change context. `F1_PROJECT`/`F1_PACKAGE` are imported at startup, so they do not undo subsequent context changes. `context --device SERIAL` changes the session's device default; `context --clear-device` restores environment/automatic selection. No process environment variables are mutated.

| Input / key | Action |
| --- | --- |
| `help` / `?` | Root help, plus session controls |
| `help project create`, `project ?`, `project create?` | Nested help from the shared command tree |
| Tab | Complete command/subcommand names, flags, enum values, project/package names and paths |
| Up / Down, Ctrl+R | Recall/search session history |
| Ctrl+C | Cancel a draft line or the running operation; keep the session open |
| `exit`, `quit`, `q`, Ctrl+D | Leave the shell |
| `tui` | Open the TUI with current selectors; return to the same command session on exit |
| `context`, `back` | Inspect defaults or leave the project context |
| `pwd` | Show the shell's current filesystem directory |
| `cd [DIR]` | Change directory; no argument/`~` goes home, `-` returns to the previous directory |
| `ls [-alh] [PATH...]` | List host files; `-a` includes hidden entries, `-l` shows details, `-h` formats sizes |
| `clear`, Ctrl+L | Clear the terminal display |


The shell starts in the directory where you launched F1. Filesystem navigation and project selection are independent: `cd` changes where relative paths resolve, while the selected project stays active. `pwd` reports the physical directory; `cd -` prints its destination. Long listings show permissions, link counts, numeric UID/GID, size, modification time and symlink targets. Use `ls --help`, `help cd`, or `cd?` for builtin help. Directory listings and path validation use F1's shared filesystem API. With global `--json`, `pwd`/`cd` return directory strings and `ls` returns structured listings; `clear` emits nothing when redirected or in JSON mode.

```text
FirstProject> pwd
FirstProject> ls -alh
FirstProject> cd "~/F1Projects/FirstProject"
FirstProject> ls Android
FirstProject> cd -
FirstProject> clear
```

Interactive shell startup displays the bundled red ASCII logo and one random hacking-themed message. The logo uses foreground color only, preserving your terminal background. `--quiet` hides the greeting, and scripted/piped, JSON and clipboard sessions do not print the banner. `--no-color`, `NO_COLOR` and `TERM=dumb` keep it plain.

Terminal colors use F1's teal accent for prompts, command words, headings and directories, green for executable files, purple for symbolic links, and red for errors. Colors are disabled with `f1 shell --no-color`, `NO_COLOR`, `TERM=dumb`, JSON/clipboard output, or redirected stdout. Colored prompts retain normal cursor movement, editing and completion.

Spaces and literal special characters use single/double quotes or backslash escaping. Unquoted semicolons chain commands, stopping at the first failure. A malformed line is rejected before any command on that line executes. Quoted `?` search values remain literal. This is an application command language: variable/command substitution, glob expansion, host commands, redirection, `&&` and pipelines are not evaluated. Use your normal terminal's pipes with one-shot F1 commands.

```text
FirstProject> search -- "-annotations token"
FirstProject> show app; show file
FirstProject> --package com.example.other show app --json
```

History is in memory by default. `f1 shell --history` opts into a private `shell-history` file beside the project registry. History is bounded to 1,000 entries, appends under a process lock and ignores commands beginning with a space. Default sessions do not load or save disk history.

For automation, redirected stdin and repeated `--command`/`-c` execute without prompts, banners or a line editor. They stop at the first failure and return its nonzero exit status; Ctrl+C returns 130. `exit` stops the remaining sequence. JSON results are consecutive JSON documents (Logcat/memory streams remain NDJSON).

```sh
f1 --json shell -c 'project open FirstProject' -c 'apk list'
printf '%s\n' 'project open FirstProject' 'show app --json' 'exit' | f1 shell
```

## CLI conventions

```text
f1 [global options] <group> <command> [arguments/options]
```

Run `f1 --help`, `f1 project --help`, or `f1 annotation add --help` to discover each level. Global options work before or after subcommands.

| Option | Meaning |
| --- | --- |
| `-p, --project NAME_OR_DIRECTORY` | Select a project; also configurable with `F1_PROJECT` |
| `-a, --package PACKAGE` | Select an application within that project; also `F1_PACKAGE` |
| `-s, --device SERIAL` | Select an authorized ADB device |
| `--json` | JSON for ordinary commands; newline-delimited JSON events/entries for memory and Logcat streams |
| `-q, --quiet` | Hide progress and informational stderr output; errors still appear |
| `--no-color` | Disable terminal colors; redirected output and `NO_COLOR` also disable CLI colors |
| `--copy` | Copy the final result or selected field instead of printing it |
| `-h, --help` | Command help |
| `-V, --version` | Version |

Project resolution is: explicit `--project`/`F1_PROJECT`, then a project containing the current directory, then the most recently used registered/discovered project. `project use` updates the last-used project. Duplicate project display names require a directory selector.

Application resolution uses explicit `--package`/`F1_PACKAGE`, the saved application selection when available, or the sole APK. If the project has several APKs and no selection, F1 asks you to pass `--package` rather than guessing.

Device operations use `--device`, `ANDROID_SERIAL`, or the single authorized device. Zero, offline, unauthorized or ambiguous devices produce an error. Once an operation starts, its serial is pinned. `F1_FRIDA_DEVICE` separately overrides the Frida connection ID when configured.

Human-readable output uses the same color renderer in one-shot commands and the interactive shell. Headings and paths use F1's teal accent; component types have distinct colors; permissions show protection levels in color; hashes, numbers, tool availability and device states are styled. Annotation categories and annotated search previews reuse their TUI colors. Nested results retain their structure, source/device text previews use syntax colors, and success/progress/error messages are colored. Table alignment is computed before ANSI styling. `--no-color`, `NO_COLOR`, `TERM=dumb`, redirected output, JSON and clipboard output suppress color escapes; stdout and stderr are checked independently.

Normal output goes to stdout. Progress, warnings and errors go to stderr. JSON output contains no progress text or ANSI escapes. Human tables abbreviate long cells; JSON preserves values. Exit codes are `0` for success, `1` for an operation/dependency error, `2` for command-line syntax errors, and `130` for interruption. Closed output pipes exit cleanly.

### Projects

```sh
f1 project create --name "FirstProject" --apk /Downloads/test.apk
f1 project create --name "MultiApp" --apk first.apk --apk second.apk
f1 project create --name "Research" --path "$HOME/Workspaces"
f1 project list
f1 project show "FirstProject"
f1 project use "FirstProject"
f1 project open "FirstProject"        # enters its interactive command shell
f1 --project "FirstProject" tui       # opens the full-screen TUI
f1 project register /path/to/existing/project
f1 project rename "FirstProject" --name "RenamedProject"
f1 project remove "RenamedProject"
f1 project upgrade /path/to/legacy/project
```

`--path` is the **parent directory**. The default is `~/F1Projects`; `--name Research --path ~/Workspaces` creates `~/Workspaces/Research`. Without `--apk`, the CLI can create an empty workspace for later imports. Each imported APK is copied into the project; originals remain unchanged. Creation/import extracts metadata and hashes, runs JADX and saves manifest analysis automatically. A partial JADX run remains visible in the project's status/log files.

`project rename` changes the display name, not the directory. `project remove` unregisters a project and preserves its contents. An exclusion prevents default-root discovery from silently re-registering it. Use `project register PATH` to restore registration.

Permanent deletion is explicit:

```sh
f1 project remove "Research" --delete-files --yes
```

Without `--yes`, permanent deletion requires typing the project name in an interactive terminal. It refuses to prompt when stdin is redirected. Protected project-root/home locations are rejected.

### APK management and actions

```sh
f1 apk list
f1 apk use com.example.app          # persists the application selection
f1 apk add --apk another.apk --apk third.apk
f1 --package com.example.app apk install
f1 --device emulator-5554 apk launch
f1 apk launch --activity .MainActivity
f1 apk virustotal --hash sha256
f1 apk virustotal --hash sha1 --open
```

`apk install` uses Android install sessions with `-r`: bytes transferred are reported on stderr, followed by a separate finalizing stage and Android's actual result. Failed/cancelled transfers abandon their known install session. Compatible updates retain app data. Signature/version/storage errors are reported; F1 does not uninstall an existing application or grant permissions automatically.

Launch uses the saved launcher unless `--activity` is supplied. `f1 apk launch --component com.example.Worker` invokes an exported manifest component with default parameters; the same command works in `f1 shell`. In **Static → Main Components**, exported components also have **Launch** in their Enter menu. Activities/aliases use `am start`, services use `am startservice`, and receivers use `am broadcast`, with an explicit component and no custom action, category, flags, URI or extras. Providers are contacted using `content gettype --uri content://AUTHORITY` with the first declared authority ([Android's content command](https://android.googlesource.com/platform/frameworks/base/+/refs/heads/main/cmds/content/src/com/android/commands/content/Content.java)). A provider may reject its root URI or require permission; device errors are shown in the footer. All adapters call `Workspace::launch_component`. VirusTotal prints a report URL; only `--open` starts a browser. It never uploads the APK. Supported hash selectors: `md5`, `sha1`, `sha256`.

A project can contain multiple packages; importing another APK with an existing package name is rejected. Keep different versions of the same package in separate projects.

### Analysis and decompilation

```sh
f1 analyze static                    # refresh aapt2 metadata, hashes and manifest modules
f1 analyze static --all              # every APK in the project
f1 analyze all --all                 # JADX, then metadata/static refresh
f1 decompile run
f1 decompile run --all
f1 decompile files
f1 decompile view sources/com/example/MainActivity.java
f1 decompile view resources/AndroidManifest.xml --number
f1 decompile view sources/Main.java --line 10 --end-line 30 --json
f1 decompile edit sources/Main.java   # interactive Vim, no full-screen F1 required
```

Source paths are relative to the selected APK's `Decompiler` directory, or absolute paths inside it. Paths resolving outside it are rejected. Source previews support UTF-8 text up to 2 MiB, normalize tabs to four spaces, and apply the same syntax/annotation colors as the TUI when stdout supports colors. `--number` adds line numbers. Piped output remains plain text unless JSON is requested.

JADX output/status is stored in `Decompiler/jadx.log` and `Decompiler/status.txt`. Explicit `decompile run` returns an error when JADX fails, including partial-output status. Imported projects retain metadata even when a tool leaves only partial decompilation. Static component/permission refresh needs a decoded manifest.

Persistent open files are available to both frontends:

```sh
f1 decompile open sources/Main.java --line 42 --column 5
f1 decompile tabs list
f1 decompile tabs use sources/Main.java
f1 decompile close sources/Main.java
# Alias within the tabs group:
f1 decompile tabs close sources/Main.java
```

Opening selects the file for the next TUI session and stores its cursor. `tabs use` requires an already-open file. Up to 100 files can be open per APK. Viewing a file is stateless; opening it persists it.

### Semantic renaming / de-obfuscation

In the Decompiler preview, hold **Ctrl** to underline the identifier under the cursor, then press **Enter** to follow its definition. **Ctrl+Click** follows the clicked identifier. Terminals with the enhanced keyboard protocol can report Ctrl on its own; otherwise use **Ctrl+G**, then **Enter** (or Ctrl+Enter where supported). Esc cancels link mode. Normal Enter keeps the current-file menu. **Alt+Left / Alt+Right** moves through definition history. Destinations open as persisted file tabs, with the declaration visible and selected in the file browser. F1 requests full key/modifier events only while navigating a Java preview. Editors, fields, searches and dialogs use native terminal text, preserving Shift, Caps Lock, punctuation and the active keyboard layout; Shift+Enter and Ctrl shortcuts remain available.

Declaration lookup uses JADX class/field/method/register identities, including overloaded methods, parameters and locals. For `Activity2Kt.fixedIV`, activating `Activity2Kt` opens the class and activating `fixedIV` opens the field declaration. It runs in the background; moving away cancels obsolete lookups, and quitting stops the owned worker. External SDK symbols and removed/inlined symbols may have no source declaration. Edited or outdated source is rejected instead of jumping to incorrect coordinates.

```sh
f1 decompile definition sources/com/example/Activity2.java --line 42 --column 35 --json
# Also open the destination in the saved editor session:
f1 decompile definition sources/com/example/Activity2.java --line 42 --column 35 --open
```

CLI, shell, TUI and the AI `go_to_definition` read tool call the same `Workspace::definition` API. Coordinates are 1-based Unicode characters; supply `--source-hash` to guard a previously read source version. Definition lookup does not rename or edit source.

In the Decompiler preview, place the cursor on a class, method, field, parameter, or local variable and press **F6**, or choose **Rename symbol** from the current-file Enter menu. Enter applies the new Java identifier; Esc cancels; Ctrl+U clears the input. Submitting an empty name resets that symbol's user alias. F2 remains Logcat.

Renaming uses JADX's symbol metadata and `JadxCodeRename`/`JadxCodeRef` code-data—the same identity-based mechanism used by JADX GUI. Variables use register/SSA identities; methods include their signatures. JADX regenerates real references across source files, including related overrides. A same-named unrelated variable, field, method overload, string literal, or comment is not renamed by text matching. Constructors resolve to their class. Source-only aliases do **not** change APK bytecode, manifest names, reflection strings, JNI names, or the original names required by Frida.

```sh
# Inspect exact symbols/references and their 1-based Unicode line/column positions:
f1 decompile symbols sources/com/example/MainActivity.java --json

# Rename the symbol at that cursor, optionally protecting a previously read version:
f1 decompile rename sources/com/example/MainActivity.java \
  --line 42 --column 23 --name initializePreferences
# Add --source-hash HASH from symbols or view --json for stale-source protection.

f1 decompile renames --json
# Reset an alias by targeting its current displayed occurrence:
f1 decompile rename sources/com/example/MainActivity.java \
  --line 43 --column 23 --name ''
```

The same commands work inside `f1 shell`. All adapters call `Workspace::symbols`, `Workspace::renames`, and `Workspace::rename_symbol`; the core has no frontend or AI-provider dependency. Writable AI profiles receive `list_symbols` and `rename_symbol`. AI must read the current source line first, supply its source hash, and re-read changed files after renaming. Read-only profiles cannot rename. For example: `f1 ai ask "Rename KLOW to a descriptive name based on its behavior, using JADX semantic renaming"`.

Mappings and original-class-to-source paths persist per APK in `Decompiler/.f1-renames/renames.json`, bound to the input APK hash and JADX version. They survive restarts and are reapplied by `decompile run` / `r`. Class renames move source files; component-to-source links, open-file paths, and annotation document paths follow the new file. Annotation excerpts keep their original evidence: unchanged unique excerpts relocate; changed or ambiguous excerpts remain saved as stale marks for review.

The TUI runs renames in an owned background worker; navigation remains available. F6 in the preview cancels a running rename. Quitting cancels and reaps its Java process. Shared analysis locks serialize JADX writers. The adapter uses JADX CLI defaults, including its synthetic-name length limits, to match imported output. JADX resolves the affected source owners, users, and override-related methods; only those files are regenerated and replaced, with rollback on failure. Unrelated source files—including hand edits or imperfect third-party decompilation—remain untouched and cannot block a rename. An edited affected file is protected, with its exact path in the error. Renaming also rejects stale previews, invalid Java identifiers, conflicting names in the same scope, external library symbols, and symlinked source trees. Explicit `decompile run` / `r` still regenerates all sources and reapplies aliases. Resources and reporting data are not rewritten by aliases.

This adapter is tested against **JADX 1.5.6** and requires a **JDK 17+** compatible with the installed JADX. It uses the locally installed jars and does not download dependencies at runtime. Standard JADX distributions and Homebrew installs are detected automatically. For a custom install, set `F1_JADX_CLASSPATH='/path/to/jadx/lib/*'`; optionally set `F1_JAVA=/path/to/jdk/bin/java`. Use the same JADX version for persisted mappings. JADX decompilation errors are returned in the rename result; review any affected source.

### Recursive AI de-obfuscation

Press **F7** in a project to configure **Run / Resume / Stop**, or choose **AI → Deobfuscate** in the Decompiler file menu to prioritize the current Java file. Enter class priorities or `CLASS#method` priorities separated by commas, set the traversal depth/class/rename budgets, and select a configured AI profile by name (blank uses the active profile). Ctrl+S starts the job. Closing the dialog leaves the job running; F7 reopens progress and Stop. Normal navigation remains available. Quitting cancels the owned AI/JADX processes and keeps aliases already committed.

The workflow improves identifier names through the existing semantic rename API:

1. Build a dependency graph from JADX's bytecode usage metadata, without decompiling the whole APK.
2. Queue explicit priorities first, then the manifest application, launcher/exported components, and remaining activities/services/receivers/providers. Activity aliases resolve to their target class.
3. Follow class dependencies breadth-first to the configured depth. Each original class is queued once, including cycles. Common Android/Java/Kotlin/library namespaces are excluded by default; explicitly prioritized roots are honored.
4. Inspect each class's real JADX symbols. Preserve existing user/AI aliases and descriptive names. Prioritized functions come first. Models receive bounded complete class or method context, small direct-dependency sources when available, and prior dependency summaries. Large methods that do not fit are reported as uncovered.
5. Ask the configured model for strict JSON naming proposals tied to opaque symbol IDs. Validate IDs, names, explanations, and confidence. Resolve the original symbol again before **every** accepted rename, so earlier changes cannot leave stale line numbers or file paths. JADX updates real references, with the same edit/concurrency protections as manual renaming.

```sh
# Read the queue without calling AI or applying aliases:
f1 ai deobfuscate plan --max-classes 30 --depth 3 --json

# Priorities may be repeated. JVM signatures disambiguate overloads:
f1 ai deobfuscate run --profile Groq \
  --priority com.example.MainActivity \
  --priority 'com.example.a#b(Ljava/lang/String;)V' \
  --depth 3 --max-classes 30 --max-renames 60

# Suggestions only, including with a read-only profile:
f1 ai deobfuscate run --dry-run --profile local
f1 ai deobfuscate status --json

# Stop from another terminal, then resume the saved work:
f1 ai deobfuscate stop
f1 ai deobfuscate run --resume
```

These commands also work in `f1 shell`. `--rounds` limits model requests per class (default 3); `--confidence` defaults to 0.85. `--max-renames` bounds recorded proposals/attempts, including rejected suggestions, and therefore bounds applied aliases too. `--include-libraries` enables traversal into library namespaces. Defaults are depth 3, 30 classes, and 60 proposals. A run reports **limited** when traversal, context, rounds, or proposal bounds leave work uncovered. Static usage metadata does not discover every reflection/native/runtime-loaded dependency; add explicit priorities for those classes.

Checkpoints are saved atomically in `Android/<package>/Decompiler/.f1-deobfuscation/state.json`. They contain the original APK hash, queue, summaries, suggestions, confidence/reasons, applied flags/errors, and progress. Resume reuses the saved queue and limits, skips completed classes and existing aliases, and retries interrupted/failed/limited classes. A different `--profile` may be selected on resume; other saved options, including dry-run, stay in effect. Start a fresh run to change traversal/budget settings. Stop tokens are job-specific; an old stop cannot cancel a resumed job. A per-APK lock prevents overlapping workflow workers. Three consecutive class failures stop the run for correction. The profile's existing timeout/context/output budgets still apply to each model request; changing its configuration during a run stops further requests.

All frontends call `Workspace::plan_deobfuscation`, `start_deobfuscation`, `deobfuscation_status`, and `stop_deobfuscation`. The worker reuses `ai_run`, `class_graph`, `symbols`, and `rename_symbol`. Direct providers and OpenCode receive the same bounded naming task; the model returns suggestions and has no tool execution access during this workflow. Model output is never saved as replacement Java. Changes remain JADX display aliases; original bytecode/runtime names are retained. Saved suggestions are AI inferences, with evidence and confidence available for review.

Design reference: only the naming/de-obfuscation path in [Androidmeda's de-obfuscation prompt](https://github.com/In3tinct/Androidmeda/blob/e2e5084d24a5fefbf278208eb73523b92a3f259e/prompt_deobfuscate.txt) was studied. F1's queue, checkpointing, symbol-ID proposal format, and semantic application are its own implementation.

### Static modules

```sh
f1 show app
f1 show file
f1 show app --field launcher
f1 show file --field SHA-256 --copy
f1 show file --field sha256 --json    # field aliases ignore case and punctuation
f1 show components
f1 show components --type activity --exported
f1 show component .MainActivity
f1 show permissions
f1 show permissions --status dangerous
f1 show permission android.permission.CAMERA
f1 show icon --output app-icon.png
```

- **Application Info:** icon reference, name, package, launcher, version, minimum SDK and target SDK.
- **File Info:** original name, stored path, size in bytes, MD5, SHA-1 and SHA-256. The TUI also shows the bundled Android OffSec logo.
- **Main Components:** activities (including aliases), services, receivers and providers; full names, exported state, export source and notes.
- **Component details:** grouped intent-filter actions, categories, data attributes and other manifest attributes.
- **Permissions:** permission, status, info, description and full protection level. Status is protection level, **not the connected device's runtime grant state**. App-defined declarations/resources and the bundled AOSP reference are used; unrecognized permissions remain unknown.

Component exported status includes explicit settings, manifest defaults and relevant target-SDK rules. It describes manifest declarations; component details retain the explanatory notes. `--type` accepts `activity`, `service`, `receiver`, `provider`; `--exported=false` filters non-exported entries.

### Search

```sh
f1 search "getSharedPreferences"
f1 search "MainActivity.java" --names
f1 --package com.example.app search "token"
f1 search -- "-highlights"
f1 search -- "-annotations token"
f1 search "secret" --json > results.json
```

Search is literal and case-insensitive. Without `--package`, project source search spans every APK. `--names` searches filenames. `-highlights` and `-annotations` are aliases for saved annotation search; optional text filters category, path, quote and description. Use `--` before queries beginning with `-` so they are not parsed as flags.

Search results include source path, 1-based line/display-column when applicable, preview text, and annotation ID/category for annotation results. Annotation list/show commands provide complete annotation ranges and descriptions. Stale annotations remain listed. Search stops at 1,000 matches or 50,000 visited entries, skips symlinks and tool/annotation/session metadata, and reports limits/skips. Text source searches skip binary, non-UTF-8 and files over 2 MiB.

### Code annotations

Dropdown parent items with children preview their submenu immediately when selected with the keyboard or hovered with the mouse. Up/Down continues through the parent list until Right/Enter focuses the submenu; Left returns to its parent. Highlight/AI selection menus share this behavior in Decompiler and Dynamic, including the current-file AI menu. Selection alone never executes an action.

```sh
f1 annotation add --file sources/Main.java \
  --category vulnerability --start-line 76 --end-line 82 \
  --description "Function accepts an untrusted redirect target"

f1 annotation list
f1 annotation list --file sources/Main.java
f1 annotation list --filter "redirect"
f1 annotation show --file sources/Main.java 1
f1 annotation edit --file sources/Main.java 1 --description "Updated analysis"
f1 annotation edit --file sources/Main.java 1 --category needs-review
f1 annotation remove --file sources/Main.java 1
f1 annotation undo --file sources/Main.java
```

Categories are `needs-review` (yellow), `analyzed-safe` (green), `potential-issue` (orange), `vulnerability` (red), `todo` (blue), and `interesting` (purple). Serialized JSON category names use underscores.

CLI lines and columns are **1-based Unicode-character indices**. The end line is inclusive when `--end-column` is omitted; `--end-column` is an **exclusive** 1-based column. `--end-line` defaults to the start line. JSON annotation positions remain zero-based, exclusive-end coordinates matching the normalized preview. IDs are scoped to a source file; use its path together with the ID.

Descriptions support Unicode and may be empty (maximum 16 KiB). A matching existing range updates the existing mark. Annotation actions never edit source files. After a source change, marks relocate only when the exact saved quote has one occurrence; ambiguous/missing quotes are kept as stale and are not painted. Stale marks can be inspected/removed; restoring their text makes them editable again.

Undo is persisted, so removal and undo can occur in separate CLI invocations or across a TUI restart. The history holds up to 20 changes, bounded by the 8 MiB per-source JSON limit. Oldest undo snapshots are trimmed when needed; current annotations are preserved. Each source supports up to 1,000 annotations. Invalid annotation JSON is reported and preserved. A second writer must reload if the annotation document changed after it was read.

### Android application data

```sh
f1 device list
f1 --device emulator-5554 device check
f1 device ls
f1 device ls shared_prefs
f1 device cat shared_prefs/settings.xml
f1 device search "HTB{"
f1 device search "preferences" --names
```

App-data paths are rooted at `/data/data/<selected-package>/` for the primary Android user. Relative and in-root absolute paths are supported. The shared ADB client tries an already-rooted adbd, `run-as` for a debuggable app, then existing authorized `su`. Root managers may ask for authorization. F1 does not root a device or run `adb root`.

Listings include hidden files, shared preferences, files, cache, databases and other entries. Symlinks are listed but not followed. Text previews read up to 2 MiB; other binary files produce a hex preview of up to 64 KiB. Plaintext SQLite files are detected by their file header regardless of extension and displayed as table data. The CLI and TUI use the same reading/search engine; `device cat` is a preview, not an unrestricted binary download. No app-data writes are exposed. Remote searches stop at 5,000 visited entries/1,000 results and count inaccessible paths.

SQLite previews use a private temporary snapshot of the database and its WAL (when present), capped at 64 MiB combined. Copying checks stability; if the database is changing, refresh when the application is idle. Queries use the host [SQLite CLI](https://www.sqlite.org/cli.html) in safe/read-only mode with trusted schema disabled; no SQL is run on the device. Install `sqlite3` through your OS package manager if absent (`brew install sqlite` on macOS or `sudo apt install sqlite3` on Debian/Ubuntu), and use `F1_SQLITE3` to select a compatible executable. Encrypted databases need their own decryption tooling.

In Device preview, `[` / `]` switches tables and PgUp/PgDn pages through 50 rows at a time. Text values show the first 256 characters, blobs the first 128 bytes as hex, and wide tables the first 24 columns. Arrow scrolling and `/` search work on the displayed page; the preview is bounded rather than a full-database query engine.

```sh
f1 device sqlite databases/app.sqlite3 --json
f1 device sqlite databases/app.sqlite3 --table preferences --offset 50 --json
f1 device cat databases/app.sqlite3 --json  # includes structured SQLite preview metadata
```


### Memory scanning

```sh
f1 memory scan --text 'HTB{'
f1 memory scan --text 'secret' --encoding utf8
f1 memory scan --text 'secret' --encoding utf16le --json > memory.ndjson
```

`--encoding` accepts `both` (default), `utf8` and `utf16le`. Patterns are literal strings of 1–256 UTF-8 bytes. The shared Frida bridge attaches to the selected running main process, scans readable mappings in overlapping 1 MiB chunks, and reports addresses, encoding, mapping/protection and bounded surrounding text. Text context is populated after the byte scan to avoid scanning copies created by the scanner itself.

Scans stop at 1,000 matches or 120 seconds. Unreadable chunks are counted. Ctrl+C requests cancellation, retains partial matches and unloads/detaches the agent. No memory dump is written, and no methods are hooked or target memory written. Attachment itself injects an agent. This is process-memory scanning, not a Java heap/object walk.

With `--json`, stdout is NDJSON with `kind` values `attached`, `progress`, `match`, `complete`, `error`. A match can appear first with `<context pending>` and later as a context update; identify it by `(address, encoding)`. Without JSON, the final collected results are displayed. Missing dependencies, non-running apps, device/version/attachment failures and disconnects return an error.

### Logcat

```sh
f1 logcat
f1 logcat --dump --tail 200
f1 logcat --level warn --filter 'tag:ActivityManager'
f1 logcat --filter 'package:mine -tag:Choreographer msg:token'
f1 logcat --filter 'tag~:^Main.* ~exception' --count 20 --json
f1 logcat --duration 10 --json > logcat.ndjson
```

Logcat reads the last 500 entries by default, then follows the live stream. `--dump` is a finite snapshot; `--tail` accepts 1–50,000. `--count N` stops after N matching entries; `--duration SECONDS` bounds capture time. Count/duration completion is successful; Ctrl+C returns 130. `--level` selects a minimum severity: `verbose`, `debug`, `info`, `warn`, `error`, `assert`.

The CLI and drawer share a parser and filter implementation:

| Filter | Meaning |
| --- | --- |
| plain text / `line:value` | Search the formatted entry |
| `tag:`, `pid:`, `tid:` | Tag or exact numeric process/thread ID |
| `package:`, `process:` | Package/process name |
| `msg:` / `message:` | Message text |
| `level:warn` | Minimum severity |
| `-tag:value` | Exclude a matching field |
| `tag~:regex` | Regex for a field |
| `~regex` | Regex across the entry |
| `package:mine` | Packages in the selected project, including `:service` processes |

Quote values containing spaces. Matching ignores case. Repeated positive keys are OR alternatives; different keys and exclusions intersect. Invalid regex/filters fail before capture. This is the documented filter subset, not the complete Android Studio query language.

Process names are refreshed from `ps` every three seconds; exited/unknown processes may have no mapping. NDJSON entries have timestamp, PID, TID, level, tag, process and message. Capture uses a bounded channel and reports dropped entries when output cannot keep up. CLI streaming stays bounded; the TUI retains 50,000 entries, with a 16 KiB incoming-line cap.

### Clipboard, pipelines and shell completions

```sh
f1 show app --field package --copy
f1 show file --field sha256 | pbcopy
f1 project list --json | jq '.[].name'
f1 logcat --dump --json | jq 'select(.level == "E")'
f1 completions bash > f1.bash
f1 completions zsh > _f1
f1 completions fish > f1.fish
```

Install generated completions using your shell's completion configuration. PowerShell and Elvish generation are also supported. `--copy` copies plain data/selected text; memory with `--copy` copies final results. Logcat clipboard capture requires `--dump` or bounded `--count` (at most 50,000). Linux OSC 52 fallback is used only with a terminal; redirected CLI output is never replaced with an escape sequence when clipboard helpers are missing.

The earlier `import-apk`, `analyze-static`, and `device-check` commands remain compatibility aliases. New scripts should use the grouped commands.

### Uninstalling an application

In Static → Application Info, Enter on **Package** → **Uninstall** opens a choice: Cancel, Keep data (`-k`), or Delete data. The operation targets the selected package and connected/selected ADB device in a worker. It does not remove the APK or project analysis files.

```sh
f1 apk uninstall --keep-data
f1 apk uninstall --delete-data
```

Without either flag, an interactive CLI/shell asks which option to use; noninteractive/JSON use requires an explicit flag. The underlying commands are `adb -s SERIAL uninstall -k PACKAGE` and `adb -s SERIAL uninstall PACKAGE`.

## Dynamic analysis

The Frida editor shows its cursor whenever the module is focused, in preview and edit mode. The Frida editor shows a small completion list as you type. It suggests Frida API namespaces/members, JavaScript declarations from the current script, Java class-wrapper/method-wrapper members, and enumerated component methods for variables assigned with `Java.use(...)`. Suggestions are suppressed in comments and strings. Ctrl+Space opens the list manually; Up/Down selects, Enter inserts, and Esc dismisses. Tab retains module navigation. This is offline completion with API hints, not a full JavaScript language server or type checker; it does not run scripts to discover values.

In **Intent configuration**, Enter on **Send intent** sends immediately. **Shift+Enter** on that button opens **Send intent / Copy command / Add to PoC**. The copied ADB invocation includes the configured action, data URI, category, flags and typed extras, with host/remote shell quoting preserved. Copying or adding a step does not send an intent. The PoC step is an ADB cell and uses the device selected when the notebook runs.

In the **Frida Script Editor**, **Shift+Enter** opens **Run scripts (F5) / Copy command / Add to PoC**, including while editing or selecting code. Esc closes the menu and preserves the editor state. The command is `f1 ... dynamic run --tab-id ID`; it runs that saved tab's enabled scripts, built-ins and attach/spawn mode, independently of the currently active tab. The menu saves pending editor changes first. A Frida command added to PoC is a Bash cell invoking the same saved tab with `--duration 30` and a 75-second host timeout; adjust those limits in the cell if needed. It uses `$F1_PROJECT_DIR` for the project and the notebook's device selection. Keep the saved Dynamic tab available: these command cells use its configuration at execution time. To store an independent JavaScript snapshot, use the existing selected-code **Add to PoC** action.

In either Global or component Output, Enter opens **Copy / Clear**. Copy takes the entire buffered output (including severity and script names); Clear clears only the local Output buffer. Arrow keys choose an action and Esc closes the menu. Mouse selection is also supported.

Scripts autosave after 500 ms without typing, including while you stay in the editor. Creation normalizes `hooks` to `hooks.js` and leaves `hooks.js` unchanged. Sources are real JavaScript files at `Android/<package>/Dynamic/Scripts/<tab-id>/<name>.js`; workspace JSON retains the tab configuration and a recovery copy of sources. Reload (`r` outside input) reads external script edits. Revision checks include script contents, so autosave reports a conflict and retains local edits if another editor changes a file.

In **Static → Main Components**, Enter opens **Send to Dynamic analyzer**, **Show in decompiler**, and **Copy name**. Copy name copies the complete package-qualified component name. Show in decompiler opens and pins its Java/Kotlin source in Decompiler and reveals the file in the explorer. Nested classes resolve to their outer source file when needed; aliases resolve to their target activity. Missing or ambiguous source produces an error without guessing by short filename.

In Dynamic component tabs, focus **Component details** and press Enter for **Show in decompiler**, **Copy component name**, or **Copy package**. Both views use the same source resolver and clipboard operations.

Choose **Send to Dynamic analyzer** from the Static menu. The component opens in a tab named after its short class name, such as `MainActivity`; sending the same component again selects its existing tab. `x` opens a **Cancel / Close tab** confirmation, with Cancel selected by default. Enter confirms the selected choice; Esc cancels. Confirmed closure saves pending script edits and leaves script files on disk. Stop a tab's Frida session before closing it. Global remains permanent. Component tabs contain:

- Component details: type, package, short name and exported status.
- Intent configuration: new component tabs prefill the data URI as `scheme://host` from the first intent filter declaring both URI parts (including separate `<data>` entries in that filter). Existing tabs retain saved edits. Freeform action/category inputs with manifest suggestions (F4 or the dropdown arrow), data URI, numeric/hex flags and JSON extras. Enter edits a field; Send intent dispatches the explicit intent through ADB. Extras accept strings, booleans and signed integers. Activities use `am start`, services `startservice`, receivers `broadcast`; providers do not accept these intents.
- Enumerated functions: Frida reflection lists declared methods and constructors with parameter/return types. The app must be running with Frida available; enumeration starts on opening a component tab and `E` refreshes. Select a method and press Enter, then choose Write Frida hook. The exact overload hook is appended to the current script, enabled and saved. It logs arguments/results and calls the original implementation. Custom class loaders may require app-specific scripts.
- The existing Frida editor and Output modules. Tab cycles details → intent → functions → editor → output. F5/F6 still run/stop enabled scripts.

The same component operations are available in CLI and shell:

```sh
f1 dynamic component com.example.MainActivity
f1 dynamic methods
f1 dynamic hook onCreate
f1 dynamic intent --action android.intent.action.VIEW --uri 'https://example.com' --extras '{"token":"test"}' --send
```


The Dynamic page starts with a permanent **Global** tab. Additional named tabs use the same four-panel layout and keep independent proxy fields, built-in selections, execution mode and custom scripts. Global cannot be removed. Traffic controls sit above the built-in checklist on the left; the syntax-colored JavaScript editor sits above live Output on the right. Workspace tabs appear along the bottom using the main navigation style. Custom script tabs appear inside the editor.

The Built-in Scripts list is an app-wide, disk-backed library. On first use F1 copies the five bundled defaults and their shared helper into `~/Library/Application Support/f1tool/Scripts/` on macOS, or `$XDG_DATA_HOME/f1tool/Scripts/` (normally `~/.local/share/f1tool/Scripts/`) on Linux. `library.json` stores names/IDs and relative `.js` paths. Runtime loads these files from disk; existing files and edits are never replaced by seeding. Existing project checkbox IDs remain compatible.

Select code in the Frida editor → Enter → **Save in Built-in Scripts**, enter a name and save. The exact snippet becomes a new library entry available to every project. Saving it does not enable or execute it. New projects and reloads read the same catalogue. Default and custom entries can be selected together; the shared helper preserves composition of the root/Frida artifact hooks. The library stays outside project folders, so deleting a project keeps shared scripts.

In Global's **Built-in Scripts** module, `/` opens an inline filter. The existing module title changes while a single search row is visible, without an inner bordered field. Matching checkboxes update immediately as you type; arrows select a match, Enter accepts the filter, Space toggles it, and Esc clears it. Tab moves to the next module.

In the focused **Frida Script Editor**, `/` searches the current script using the same inline search interface as Decompiler. Type a literal, case-insensitive keyword and Enter to find matches; arrows select, Enter accepts a match, and `n`/`N` move to the next/previous match. Search stays in Dynamic and checks the script identity/source hash before moving the cursor. While text editing is active, `/` remains a normal JavaScript character.

With text editing stopped, press **Shift+/** (`?`) from any module on the **Dynamic** page to search Frida CodeShare. F1 focuses the Frida Script Editor and opens CodeShare there. Enter a keyword and press Enter. The editor’s existing title changes to CodeShare search, with a single search row under its border. Results appear inside the editor module, with lavender `@author/script` labels and a distinct selected-row background; arrows select, Enter downloads a syntax-colored preview, and Enter again imports that reviewed source as a new **disabled** `.js` file in the current Dynamic tab. Esc returns to results/closes search, `/` edits the query, and Tab returns to normal module navigation. Import preserves existing files, adds a suffix for duplicate names, and logs the source URL and SHA-256. No downloaded script executes automatically. During text editing, `?` remains an ordinary JavaScript character.

CodeShare runs in a cancellable worker with bounded HTTP responses and timeouts. It uses Frida's public [`projects/search` and `project` JSON routes](https://github.com/frida/frida-codeshare/blob/main/fridasnippits/apps/api/urls.py); no HTML scraping, account, AI model or API key is required. Search returns up to 100 matches. The optional `codeshare` Cargo feature is enabled by default and is independent of both AI backends. Builds without it still support local Dynamic scripts and report that online discovery is unavailable.

The same discovery/import operations are available in CLI and shell through the shared library:

```sh
f1 dynamic codeshare search "ssl bypass" --limit 20
f1 dynamic codeshare show pcipolloni/universal-android-ssl-pinning-bypass-with-frida
f1 --project FirstProject dynamic codeshare import pcipolloni/universal-android-ssl-pinning-bypass-with-frida
# Optional: --tab ID and --name review.js; imports are saved disabled.
```


In component tabs, **Enumerated functions** shows an amber `[native]` badge for methods declared native. Lifecycle names such as `onCreate`, `onResume`, service and fragment callbacks are blue; other function names are purple. This is a name-based display classification; native status comes from Java reflection modifiers.

In the Frida editor, `d` opens a confirmation before removing the selected script from the workspace and disk. Cancel is selected initially. Source revisions are checked so a newer external edit is preserved; stop a running tab before deleting its script. At least one custom script remains in each tab.

Tab/Shift+Tab moves between Traffic, Built-in Scripts, Frida Script Editor and Output. Arrow keys choose Traffic fields/actions or built-in rows; Enter edits a field and Space toggles a script. Clicks also focus fields, toggle checkboxes and switch tabs. Host/port editing accepts Enter or Esc to finish.

| Context | Keys |
| --- | --- |
| Dynamic workspaces | `x` closes the current non-Global tab; component tabs are created through Static → Send to Dynamic analyzer; Shift+1…9 switches tabs; Alt+Left/Right cycles all tabs; click bottom labels to switch |
| Custom scripts | Ctrl+N creates a named, enabled script; `[` / `]` switches buffers; `t` enables/disables the selected buffer; `d` removes it while keeping at least one |
| Editor | Enter/`e` starts editing; arrows, Home/End, Backspace/Delete, Enter and pasted text edit JavaScript; Ctrl+T inserts four spaces; Ctrl+Z undoes and Ctrl+Y redoes editor changes; Esc ends editing; Tab changes module focus |
| Saving | Autosave saves after a short pause; Ctrl+S saves immediately; switching Dynamic tabs/projects and exiting also save; another session's conflicting changes produce an error rather than overwriting them; `r` outside input reloads, first backing up unsaved work to `Dynamic/recovery-*.json` |
| Frida | F5 runs **all checked built-ins and enabled custom scripts** in the current workspace; F6 stops; `s` when the editor is focused outside text entry toggles Attach/Spawn mode |
| Traffic | `s` starts/configures the proxy; `d` or Stop/restore restores the previous settings |
| Output | Up/Down/PgUp/PgDn scroll, Left/Right pans, End follows the latest output, `c` clears local output; errors, commands and warnings use distinct colors |

Editor shortcuts apply while its module has focus; `x` closes a workspace outside text entry. The bottom + New button and manual TUI tab creation shortcut have been removed. In editor input, letters and page numbers are inserted literally. End editing to use page navigation. F2/F3 retain their project Logcat behavior. One Frida session runs at a time across Dynamic tabs; changing page leaves it running. Switching project/APK or exiting unloads scripts and detaches. Changes to enabled scripts take effect on the next run.

### Device proxy

Start a listener in Burp Suite or another HTTP(S) proxy first, then enter its host and port. **Start proxy configures Android; it does not launch a desktop proxy server.** The default is `127.0.0.1:8080`. Loopback (`localhost`, `127.0.0.1`, `::1`) automatically uses an ADB reverse mapping so Android can reach the host's loopback listener. A hostname/LAN IPv4 address is used directly. The device serial is resolved once and pinned throughout the operation.

Android's global HTTP proxy applies to proxy-aware HTTP(S) clients; it does not redirect arbitrary sockets, QUIC or VPN traffic. HTTPS inspection needs the proxy's CA trusted by the app/device; certificate pinning may also need hooks. F1 does not install CAs or change app trust configuration.

F1 records previous global proxy settings per device before changing them, rolls back a failed start, preserves pre-existing reverse mappings, and removes only its own mapping on Stop. **The proxy stays configured until you choose Stop/restore**, including after leaving F1. `f1 dynamic proxy stop` works without opening a project, so recovery remains available after disconnects/restarts. Another F1 start on the same device is rejected until restoration. If another tool changes the proxy, F1 preserves the recovery record and reports the conflict. Existing global PAC/exclusion-list proxies are rejected before modification because Android's shell API cannot reliably restore their runtime configuration.

```sh
f1 --project FirstProject dynamic proxy start --host 127.0.0.1 --port 8080
f1 --device emulator-5554 dynamic proxy status
f1 --device emulator-5554 dynamic proxy stop
```

### Frida scripts

Attach mode targets the selected application's running main process. Spawn mode starts that package with scripts loaded before resuming it, which helps with checks that run during startup. A compatible frida-server/Gadget must already be reachable; F1 does not install or start it. Python selection is shared with the memory scanner (`F1_FRIDA_PYTHON`, the Frida CLI interpreter, then Python candidates). [Frida 17+ requires an explicit Java bridge](https://frida.re/docs/bridges/); F1 loads the installed `frida-tools` Java bridge in the same interpreter when a script uses `Java`. Install compatible `frida` and `frida-tools` there. Native-only scripts can run without that Java bridge.

The built-ins are local, bundled scripts, with no Codeshare download:

| ID | Common hooks |
| --- | --- |
| `ssl` | SSLContext/X509TrustManager and Android Conscrypt trust checks |
| `okhttp` | OkHttp 3 CertificatePinner void `check`/`check$okhttp` overloads |
| `frida` | Java File.exists checks for common Frida artifacts |
| `root` | Common `su`/BusyBox/Magisk artifacts and RootBeer boolean checks |
| `debug` | Android Debug.isDebuggerConnected/waitingForDebugger |

These hooks cover common Java implementations. Custom/native checks, obfuscated classes and other networking libraries may need app-specific scripts. Output reports installed hooks and unavailable classes. Artifact checks share one agent so root and Frida selections compose. Custom scripts are separate agents and may override the same methods; avoid conflicting hooks. `console.log/warn/error` and `send(...)` output, JavaScript errors and session lifecycle commands appear in Output. Setup has a timeout; normal sessions continue until stopped or detached. Stop requests unload/detach with a bounded fallback if the bridge becomes unresponsive. A failed spawn setup resumes the suspended process during cleanup.

```sh
f1 dynamic tabs list
f1 dynamic tabs new "Login analysis"
f1 dynamic tabs use Global
f1 dynamic show
f1 dynamic builtin list
f1 dynamic builtin save --name "Reusable CTF hook" --file hook.js
f1 dynamic builtin enable ssl okhttp root
f1 dynamic builtin disable root
f1 dynamic scripts add hooks.js --file ./hooks.js
f1 dynamic scripts list
f1 dynamic scripts show hooks.js
f1 dynamic scripts set hooks.js --file ./updated-hooks.js
f1 dynamic scripts disable hooks.js
f1 dynamic scripts enable hooks.js
f1 dynamic mode spawn
f1 dynamic run                       # Ctrl+C stops and detaches
f1 dynamic run --spawn --duration 30  # bounded capture
f1 dynamic run --duration 10 --json   # NDJSON events
f1 dynamic scripts remove hooks.js
f1 dynamic tabs close "Login analysis"
```

Commands resolve project/package/device through the same global options as other F1 commands and work unchanged inside `f1 shell`. Dynamic configuration, active workspace, selected script buffer, built-in selections and recovery copies of custom JavaScript sources are saved atomically in `Android/<package>/Dynamic/workspace.json`. JavaScript files are updated individually with atomic replacement; a file lock and revision check protect F1 writers. Script source can be imported/exported with `scripts add/set/show`; Output is shared across Dynamic tabs; live output is a bounded in-memory view (5,000 messages) and CLI NDJSON can be redirected to a file. Slow consumers receive dropped-output notices instead of unbounded memory growth. Proxy recovery records live in F1's application data directory under `device-proxy/` and are independent of project state.

## Terminal UI

In Decompiler, `r`/`R` starts a managed background JADX rerun. Existing previews and all navigation remain usable. One rerun runs at a time; additional requests report the active job. Output remains in `Decompiler/jadx.log`, with status in `status.txt`. Completion refreshes only the matching currently selected APK and preserves the current page/focus; completing an older project's job never switches projects. Quitting cancels the job, kills its process group (including wrapper/JVM children), and joins the worker. Existing partial output is retained. CLI/shell decompilation uses the same cancellable engine.

Run `f1`, `f1 tui`, or `f1 --project NAME tui`. The last project opens by default; unavailable projects fall back to the next available one. Escape dismisses active menus, searches or editing; it does not return an open project to the project list. Use the project-title dropdown to open the project library. In the project list, press `d`/Delete or choose **Delete [d]** to permanently remove the selected project and every file/folder beneath it. The confirmation shows the project name and path and defaults to Cancel; the same guarded deletion engine serves `project remove --delete-files`. `--project`, `--package`, and `--device` also configure TUI startup.

The navigation bar contains Static, Decompiler, Dynamic, Device, API, Vulnerabilities, PoC and Settings (keys `1`–`8`). Selected module focus is remembered separately for every page, including Static, Decompiler and Device; switching pages no longer resets it to the first module. Focus is saved by page name in `.f1-editor.json` and restored when reopening a project. Source/search jumps may deliberately focus their destination module. Its clickable project title/application icon opens All projects and recent-project switching. Navigation uses the application accent color. Panels use square borders, the application background and selected-row highlights. Status messages share the bottom row with shortcuts.

| Context | Keys / actions |
| --- | --- |
| Navigation | `m` / F10, then arrows/h/l and Enter; `1–8` selects a page; click navigation/title menu |
| Modules | Tab / Shift+Tab changes focus; arrows select/scroll |
| Projects | arrows + Enter opens; `n` creates; `q` quits |
| Project form | Tab fields, Enter browses APKs, Space chooses multiple, Enter/Add applies, Ctrl+S creates, Esc cancels |
| APK picker | `g` edits path, `/` filters, Space toggles, Enter adds, Esc backs out |
| Application/File Info | arrows choose a field; Enter/click opens Copy, launcher Launch, application Name Scan for vulnerabilities, file Name Install or hash VirusTotal actions |
| Static components / permissions | `s` sorts by any column, ascending/descending, or restores manifest order; `f` opens field/value filters (component Type and Exported, permission Status) with Clear filters; `/` opens live text search within the filtered rows; selection updates linked details |
| Permissions | Enter opens details/report actions; Esc closes |
| List/table filters | `/`, type to filter immediately; arrows select; Enter/Tab focuses results; Enter opens; Ctrl+U restores all rows; Esc closes |
| Code search | `/`, type, Enter to search; Tab switches query/results; arrows + Enter jumps; Ctrl+U clears; Esc closes |
| Global search | Shift+/ (`?`); on Dynamic this opens CodeShare from any module; elsewhere annotation keywords work here too; n/N cycles accepted matches |
| Decompiler browser | PNG, JPEG and WebP files preview as images using terminal graphics; selecting a file previews it; Enter/Space keeps it open; arrows/Enter/Space expand/collapse directories |
| Open files | Bottom navigation inside the preview, just above the aligned pane borders: `[active file]` in teal; filenames only; Shift+1…9 switches files; `x` closes the active file; files/cursors restore on project reopen |
| Code | arrows/hjkl move; PgUp/PgDn moves by 20 lines; Home/End and g/G jump; Enter opens Open in Vim, Add to PoC, and AI → Analyze / Deobfuscate / Write PoC; Right opens AI, Left/Esc goes back |
| Annotation selection | v / Shift+V, then arrows/hjkl; Shift+arrows also selects; Ctrl+A selects all; Esc clears |
| Highlight (both editors) | Enter/`a` → Highlight → category → description → Enter saves; Esc cancels |
| Code selection menu | Highlight submenu, contextual Remove highlight, Copy, Save as report data, Add to PoC, AI → Analyze / Write PoC; Dynamic also offers Save in Built-in Scripts. Arrows/Enter navigate; Right opens a submenu, Left/Esc backs out; 1–6 selects a highlight category |
| Annotation management | Shift+A lists; Enter jumps; e edits description; d removes; u undoes; y copies selected code |
| Device browser/preview | arrows, Enter/→/←, Tab; SQLite: `[`/`]` tables, PgUp/PgDn rows; `/` scoped search; `?` all app-data search; r reconnects |
| Memory Scanner | Tab to scanner; e edits text, Enter/s scans, b cycles encoding, Esc/Stop cancels, arrows select, Enter copies, `/` filters results |
| Logcat drawer | F2 toggles within a project; F3 switches drawer/page focus; `/` edits filter, l levels, p pauses/resumes, c clears local view, f/End follows, r reconnects, Enter copies |
| Exit/back | Esc closes selections/menus, then returns to projects; q / Ctrl+C quits |

Native application icons use Kitty, Sixel or iTerm2 graphics when supported. Unsupported terminals show a message/glyph, not block-character image approximations. Decompiled raster, vector and common adaptive-icon resources are supported. File Info's branding logo is bundled and needs no network request.

List and table searches update while typing, pasting, deleting or clearing text, including Main Components, Permissions, project/APK lists and file browsers. Matching is literal and case-insensitive. Local tables filter immediately; filename searches wait 100 ms between edits, run in the background and cancel outdated requests. Component details follow the selected filtered row. Clearing the query restores the original list; moving the input caret keeps the results. Code-text and global content searches start on Enter.

TUI minimum: **64×23**; **120×35** or larger is recommended. Unicode editing, paste, mouse selection and scrolling are supported. In Decompiler, mouse drag selects code and right-click opens the code-selection menu; right-click within a selection preserves it. Remove highlight appears only when the cursor is inside an active highlight and removes that mark. Descriptions appear beneath the Decompiler code when the caret is on a mark and in the annotation list. Dynamic Frida highlights use the same annotation engine and persist under the APK's `Dynamic/Annotations/` directory; script source remains unchanged.

Logcat pause freezes the display while bounded capture continues. Clear affects only the local view; F1 never runs `logcat -c` on the phone. Closing the drawer stops its stream. Device errors remain visible until reconnecting. The memory scanner is below the Device file/preview modules.

Activity aliases appear as `activity-alias` components, retain their own export settings/intent filters and link to the fully qualified `targetActivity`. Show in Decompiler and Dynamic function enumeration use the real target class; launch actions use the alias component name. If `aapt2` omits launcher metadata, F1 falls back to enabled manifest activities/aliases with MAIN and LAUNCHER in the same intent filter. It excludes disabled applications/aliases, explicitly unexported launchers and missing alias targets. Read-only metadata access enriches the returned value without writing; normal static refresh also updates saved metadata. These rules follow [Android's activity-alias declaration](https://developer.android.com/guide/topics/manifest/activity-alias-element).

## Workspace layout and persistence

```text
~/F1Projects/ProjectName/
├── project.json
├── .f1-editor.json                    # last application/page
└── Android/
    └── com.example.app/
        ├── file.apk
        ├── Static/
        │   ├── app_info.json
        │   ├── file_info.json
        │   ├── components.json
        │   └── permissions.json
        ├── Decompiler/
        │   ├── sources/
        │   ├── resources/
        │   ├── Annotations/
        │   │   └── <source-path-sha256>.json
        │   ├── editor-state.json
        │   ├── jadx.log
        │   └── status.txt
        ├── Dynamic/
        │   └── workspace.json
        ├── API/
        │   └── endpoints.json
        └── Device/
```

Directories may also contain extracted icons, cache fingerprints and process lock files. Annotations and source-view sessions are excluded from source search/explorer metadata.

The project registry is `~/Library/Application Support/f1tool/projects.json` on macOS or `${XDG_DATA_HOME:-~/.local/share}/f1tool/projects.json` on Linux. Default-root project folders are discovered automatically; unregister exclusions are stored beside the registry. Project manifests retain name, location, timestamps and APK records.

Metadata writes are atomic. Project registry mutations and decompilation use advisory process locks. Annotation and editor-session writers also check the loaded file fingerprint: if another frontend changed that state, a stale writer fails and asks you to reload rather than silently overwriting it. Avoid manually editing generated files while an operation is active. These protections cover F1's own writers; unrelated external programs do not participate in advisory locks.

## Configuration

| Variable | Meaning |
| --- | --- |
| `F1_PROJECT`, `F1_PACKAGE` | Default CLI/TUI project and application selectors; command options take precedence |
| `F1_ADB` | ADB executable |
| `ANDROID_SERIAL` | Default ADB serial when `--device` is absent |
| `ANDROID_HOME`, `ANDROID_SDK_ROOT` | SDK discovery roots |
| `F1_AAPT2` | aapt2 executable |
| `F1_JADX` | JADX executable |
| `F1_JADX_CLASSPATH` | Optional JADX Java API classpath for semantic renaming, usually `/path/to/jadx/lib/*` |
| `F1_JAVA` | Optional JDK Java executable used by the semantic rename adapter |
| `JAVA_HOME` | Java runtime for your tool setup |
| `F1_VIM` | Vim-compatible executable |
| `F1_FRIDA_PYTHON` | Interpreter containing the Python `frida` module |
| `F1_FRIDA_DEVICE` | Frida device ID override |
| `NO_COLOR` | Disable CLI colors |
| `XDG_DATA_HOME` | Linux registry location |

Executable overrides are executable paths, not shell command strings. Paths with spaces are passed as literal arguments. F1 never interpolates APK paths, activity names or query text into a host shell command.

## Shared Rust API and architecture

The package builds a `f1tool` library and the `f1` executable. Three separately enabled frontend adapters sit above the library: one-shot CLI, interactive shell and full-screen TUI. `Workspace` resolves context and exposes typed project, APK, metadata, source, annotation, device, analysis, session and tool operations. Lower-level modules expose the same engines used by the TUI and CLI, including streaming events and cancellation. Shared command presentation handles tables/JSON; frontend adapters handle prompts and terminal input; it does not reimplement analysis or tool algorithms.

```rust
use f1tool::api::Workspace;

fn main() -> anyhow::Result<()> {
    let workspace = Workspace::new()?;
    let project = workspace.project(Some("FirstProject"))?;
    let application = workspace.application(&project, Some("com.example.app"))?;
    let metadata = workspace.info(&application)?;
    println!("{} ({})", metadata.app.name, metadata.app.package);
    Ok(())
}
```

| Module | Responsibility |
| --- | --- |
| `api`, `api::actions` | Workspace facade, context resolution, typed results, shared report/component action coordination and settings access |
| `ai` | Profiles/credentials and shared cancellable task lifecycle, context and history |
| `ai/backend` | Backend contract and selection; optional direct model API loop or OpenCode ACP adapter |
| `ai/tools`, `ai/tool_session`, `ai/dynamic_tools` | Shared tools, source evidence, capability checks and Dynamic adapters for both AI backends |
| `ai/interaction`, `api/instrumentation` | Question/reply contracts, exact-plan approval, script transactions and bounded instrumentation |
| `ai_tui` | AI task/operation display, contextual selection handoff, focus and streamed rendering; uses `Workspace::ai_run` |
| `codeshare` | Public JSON search/fetch, source fingerprints and cancellable workers shared by TUI/CLI/shell |
| `scripts`, `workflow_tui` | Persistent shared script library and typed confirmation/name dialogs over the common APIs |
| `settings_tui` | AI settings forms and widgets; calls the same settings API as CLI/shell |
| `endpoints`, `api::endpoints`, `endpoints_tui` | Deterministic endpoint parsing, atomic per-APK inventory and background table/source preview |
| `store`, `locking` | Project persistence, registry and writer coordination |
| `analysis`, `manifest` | aapt2/JADX integration, hashes, manifest components and permission catalog |
| `renames`, `assets/jadx/F1Jadx.java` | Semantic symbol resolution, JADX aliases, source regeneration and persistent rename metadata |
| `deobfuscation` | Manifest/dependency planning, strict AI naming proposals, checkpointed background workflow and cancellation |
| `deobfuscation_tui` | F7 workflow configuration and progress; delegates to the shared workspace API |
| `rename_tui` | Rename dialog, owned background task, cancellation and source/tab refresh; delegates to the shared API |
| `filesystem` | Typed host directory listings and path validation; shared by shell navigation and available to other frontends |
| `source`, `annotations`, `editor_session` | Shared source validation/reading, annotations/undo and open-file state |
| `dynamic` | Shared Dynamic persistence, transactional proxy routing, Frida session lifecycle/events |
| `device`, `install`, `memory`, `logcat` | ADB/Frida engines, streamed events, timeouts and cleanup |
| `command` | Shared clap command grammar, dispatcher, typed context effects, human/JSON output; no calls into a frontend |
| `cli` | One-shot command adapter; initializes cancellation and invokes the shared dispatcher |
| `shell` | Line editor, completion, session context, help aliases and history; invokes the same dispatcher |
| `main` | Selects an enabled frontend; handles explicit transitions such as `tui` |
| `tui`, `app`, `content`, `ui`, `input` | Terminal lifecycle, view state, interactions and rendering |
| `highlight`, `icon`, `editor`, `item_actions` | Source/icon rendering, editor handoff and shared clipboard/browser/launch actions |

Each frontend is a Cargo feature. The defaults enable all three plus `ai-model-api`, `ai-opencode`, `ai-keychain`, and `codeshare`; none requires another frontend. The shared `commands` feature is pulled in by `cli` or `shell`. `tui` gates the TUI's application state, widgets, terminal lifecycle and image protocol dependency. Shared source coloring/rendering utilities remain available to command output.

```sh
# One-shot CLI only: no shell or TUI frontend
cargo build --no-default-features --features cli,ai-model-api,ai-opencode

# Interactive shell only: no one-shot CLI or TUI frontend
cargo build --no-default-features --features shell,ai-model-api,ai-opencode

# TUI only: no command parser, CLI adapter or interactive shell
cargo build --no-default-features --features tui,ai-model-api,ai-opencode

# Both command interfaces, without the TUI
cargo build --no-default-features --features cli,shell,ai-model-api,ai-opencode

# Remove OpenCode, retain every frontend and direct model APIs
cargo build --no-default-features --features cli,shell,tui,ai-model-api

# Remove direct model APIs, retain every frontend and OpenCode
cargo build --no-default-features --features cli,shell,tui,ai-opencode

# Application library without any frontend or AI backend
cargo check --no-default-features --lib
```

A shell-only build starts the shell on bare `f1`; a CLI-only build prints help on bare `f1`. Unavailable frontend commands are omitted from the shared help tree. A TUI-only build accepts `f1`/`f1 tui` plus basic help/version flags. The API does not call any frontend. The shared command dispatcher returns typed selection effects, which the shell applies to its own context; the one-shot adapter discards them after the API has persisted the requested change.

To add a capability, implement it in the application/domain API first, then expose it through a small shared command handler and/or TUI action. Keep stdout formatting and terminal widgets out of workspace operations.

## Development and tests

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --release --locked

# End-to-end CLI tests: temporary projects, mock aapt2/JADX/ADB/Frida, no device
python3 tests/ai_settings.py target/release/f1
python3 tests/ai_analysis.py target/release/f1
python3 tests/cli_workflows.py target/release/f1

# Interactive shell, TUI persistence and installation/Logcat fixtures
python3 tests/shell_pty.py target/release/f1
python3 tests/annotations_tui.py target/release/f1
# Requires JADX and a JDK; creates its own bytecode fixture:
python3 tests/definitions_tui.py target/release/f1
python3 tests/dynamic_wait.py
python3 tests/logcat_install_tui.py target/release/f1

# Frida bridge/agent fixtures; no live attachment
python3 tests/dynamic_workflows.py target/release/f1
python3 tests/dynamic_tui.py target/release/f1
python3 tests/poc_terminal.py target/release/f1
python3 tests/import_progress_tui.py target/release/f1
python3 tests/background_jadx_tui.py target/release/f1
python3 tests/dynamic_bridge_test.py
node tests/dynamic_builtins_test.js
python3 tests/memory_bridge_test.py
node tests/memory_agent_test.js
node tests/memory_agent_test.js --cancel
```

Tool/network-dependent Rust tests are ignored by default. With aapt2, JADX and Java configured, run selected ignored tests explicitly. The semantic rename integration creates its own bytecode fixture using a JDK and tests scoped variables/fields/overloads, overrides, class-file moves, reset, persisted re-decompilation, annotations, open-file state, and edited-source protection: `cargo test --test semantic_renames -- --ignored`. The definition tests also cover class/field/local/overloaded-method declarations, renamed paths, non-symbol text and stale hashes. It does not use a device or AI service. CI checks macOS and Linux and builds all frontend combinations plus the core-only library. A real-device setup is needed to validate permissions, platform-specific ADB behavior and live Frida compatibility beyond fixtures.

`cargo test --test ai_deobfuscation -- --ignored` runs the recursive naming integration with a real JADX/JDK fixture and a **local fake streaming model**. It checks bytecode dependency traversal, stop/resume tokens, concurrent-worker exclusion, multiple semantic aliases after line shifts, and persisted progress. It never calls a configured AI provider or changes a user project.

## License and attribution

F1 source is distributed under the [MIT license](LICENSE). The offline Android permission reference is derived from AOSP Android 16/API 36; see [NOTICE](assets/NOTICE-Android.txt) and its [Apache-2.0 license](assets/LICENSE-Android.txt). The File Info logo comes from [Android OffSec](https://androidoffsec.withgoogle.com/images/redteam_logo.svg); the provided SVG and its original embedded PNG are bundled.

CLI design follows familiar Unix conventions and the [Command Line Interface Guidelines](https://clig.dev/), using [clap](https://docs.rs/clap/latest/clap/) for parsing/help/completions. Tool references: [JADX](https://github.com/skylot/jadx), [Android Logcat](https://developer.android.com/tools/logcat), [Android Studio filter syntax](https://developer.android.com/studio/debug/logcat), and [Frida](https://frida.re/docs/android/).


Decompiler annotation navigation: with **Decompiled files** focused, `Shift+/` opens project search in that module. Use `-annotations` or `-highlights` (optionally followed by a description, category or code filter); `--annotations` and `--highlights` are aliases. Results use package-relative paths. Enter/Tab leaves the input, arrows preview results immediately, Tab switches to code, and `/` edits the query. The results remain available until Esc or leaving Decompiler. With **code preview** focused, `Shift+/` searches literal strings across decompiled files, including strings beginning with `-annotations`. Long annotation descriptions wrap in the preview's bottom card; scroll over that card or use `Alt+PageUp` / `Alt+PageDown` while code is focused. AI's existing `search_project` tool and CLI/shell project search share the annotation keyword search API.

### AI panel commands and progress

The AI panel renders Markdown headings, emphasis, lists, bordered tables and syntax-colored fenced code blocks while responses stream. Tables align columns, wrap long values and preserve inline styling; narrow panels use labeled rows. The same renderer serves PoC Markdown cells. AI and Logcat belong to the current project: they stay open across its pages, then close, cancel active work and clear their in-memory state when leaving or switching projects. Saved AI history stays on disk. These panels cannot open on All projects, project creation or global Settings. Live activity rows show the actual file reads, searches and saves, with a spinner while work is running and completion/failure marks afterward. A task plan shows progress only when the agent supplies a plan; unbounded work uses a spinner. These are tool/work summaries, not private model reasoning.

Type `/` in the AI prompt to open its command picker. Up/Down selects; Tab or Enter completes a command, then Enter runs it. Esc dismisses suggestions. Existing question/approval replies remain separate from commands.

| Command | Action |
| --- | --- |
| `/help` | Show the command reference locally |
| `/models` or `/model` | List and choose profiles already saved in Settings |
| `/model "Profile name"` | Select that profile for subsequent panel requests |
| `/model default` | Follow the default configured in Settings |
| `/analyze [file\|selection\|project\|PATH] [-- instructions]` | Analyze code with the shared source-context and annotation APIs |
| `/scan …` | Alias for `/analyze` |
| `/poc [file\|selection\|PATH] [-- instructions]` | Prepare/update a PoC for review using the shared PoC API |
| `/skills`, `/skill ID`, `/skill clear` | Inspect/select installed skills |
| `/tools`, `/detach` | Toggle tools or detach selected code |
| `/cancel`, `/clear` | Cancel work or start a new conversation |

Paths are relative to the selected APK's `Decompiler` folder. With no target, analysis uses selected/attached code, then the open file. `file` always means the whole open file. A model switch preserves the panel's conversation and leaves the saved Settings default unchanged; finish or cancel running work before switching. `/help`, `/models` and skill listing do not contact an AI provider. Unknown slash commands produce a local error.

```text
/analyze sources/com/example/MainActivity.java -- Trace callers and annotate preference writes
/analyze selection -- Explain this function's inputs and security assumptions
/analyze project -- Prioritize exported activities and deep links
/poc file -- Include Frida and ADB steps; save without executing
```

Rendering and command handling are separate TUI modules. All AI requests still go through `Workspace::ai_run`, and file/selection analysis and PoC commands use the same context builders as CLI, shell and editor menus. Markdown parsing is an optional TUI dependency; headless/core builds do not include it.

### Ending AI sessions and running saved PoCs

`/exit` cancels any current AI work, ends the conversation and hides the AI panel. It also works while AI is waiting for a reply/approval. Saved annotations, notebooks and run outputs remain on disk.

PoC Markdown cells render headings, lists, emphasis, tables and fenced code while outside edit mode. Press `e` to edit the original Markdown; leave edit mode to preview it. Rendering never changes the saved source. Markdown and evidence snippets do not execute or show output modules.

In the AI prompt, use `/run-poc` to choose a saved notebook, or specify its ID/name and an additional goal:

```text
/run-poc -- Run this and find the flag
/run-poc 4 -- Run step by step and explain the outputs
/run-poc "Deep link CTF" -- Stop if a prerequisite fails
```

The chooser keeps your additional prompt. The execution task reads the saved cells and hashes, skips evidence cells, applies the configured Ask/Auto policy to each exact executable step, waits for its result and inspects saved output before continuing. Failure, timeout, cancellation or a declined approval should stop the workflow; the agent must ask before retrying or changing the plan. It reports observed results instead of assuming success. The normal chat can also accept a request such as “run PoC4 and find the flag.”

CLI and interactive shell use the same task preparation and runner:

```sh
f1 ai run-poc 4 --prompt "Find the flag in the observed output"
f1 ai run-poc "Deep link CTF" --prompt "Check prerequisites first" --dry-run
```

Omit the notebook to let AI list candidates and ask you to choose. Interactive execution approvals use the existing CLI/shell question flow; non-interactive clients cannot approve by piping text. The `poc-run` skill exposes reading/output/execution tools and consent-gated cell updates. Updates are rejected until the user approves repairing that specific notebook after a failure. Read-only AI profiles cannot execute. `read_poc_output` pages saved output, including portions beyond a tool's initial preview. Bounded capture is explicitly reported if the underlying run reached its output limit.

The provider-independent APIs are `Workspace::ai_poc_run_context`, `prepare_poc_run`, `execute_poc` and `poc_output`. No frontend or AI backend owns a second execution engine. PoC and AI Markdown share one optional TUI renderer.


### AI question controls and PoC repair

All AI questions use the same TUI cards. Confirmations show **Yes / No**, with **No** selected initially. Use Left/Right or Tab, then Enter, or click a button. `y`/`n` selects a button; Enter confirms. Esc declines. A held Enter key does not confirm repeated events. Review long action details with PageUp/PageDown or the mouse wheel.

Questions with suggested answers use an arrow-selectable list. Enter/click chooses an option; Tab or **Write an answer…** opens a text field with **Send / Skip** controls. Questions without options open that field directly. `/exit` and `/cancel` remain available while waiting (type `/` from the choices to open command entry). F9 lets you inspect the project without answering yet. CLI/shell keep their existing terminal question flow.

In Ask mode, when a PoC run fails or setup cannot complete, F1 asks **Allow AI to modify this PoC?** before returning the failure to the agent. Yes grants cell-update/add permission for that notebook during the current task; No blocks repair writes and tells the agent to stop. AI can inspect related source/metadata, read the current notebook revision and save corrected steps through the shared `edit_poc` API. It cannot use that consent to change another notebook. Another failure requires fresh repair consent. Saving a fix does not execute it: reruns use the same Ask/Auto policy. Read-only profiles cannot run or modify cells.

### Configurable shortcuts

Open **Settings → Shortcuts**. The table lists operations, their current bindings and their original defaults. `/` filters by operation, group, ID or key. Select a row and press **Enter** or **e**, press the new key combination, then **Enter** to save; **Esc** cancels. Changes apply immediately and persist across projects and restarts. **r** restores the selected operation, **R** asks before restoring all defaults, and **l** reloads settings changed by another F1 instance.

Defaults match the existing shortcuts. Assignments replace an operation's configurable aliases. Conflicts are rejected when operations can be active in the same context, including global keys and unchanged defaults; independent views may reuse a key. Uppercase/Shift keys and `Shift+/` (`?`) are normalized across terminal keyboard protocols. Text input, cursor movement and dialog navigation retain their standard controls; global commands that work during typing require an F-key or Ctrl/Alt combination. Some modifier combinations depend on terminal support.

Bindings live in `shortcuts.json` beside the project index (the path is displayed in Settings), independently of AI profiles and project data. The versioned registry uses stable operation IDs; saves use validation, atomic replacement, a process lock and stale-write detection. Invalid files are preserved and reported. Keyboard routing calls the existing operation handlers and workspace APIs; mouse actions and CLI/shell commands keep the same implementation. The shortcut modules are part of the optional `tui` feature.


### HTTP PoC cells and AI execution consent

PoC’s Add cell menu includes **HTTP request**. Its source is an editable raw request with an absolute URL:

```http
POST https://example.test/api/check HTTP/1.1
Content-Type: application/json
Accept: application/json

{"value":"baseline"}
```

Run it with the normal cell-run shortcut. The response status, headers and body appear beneath the cell, with wrapping and the existing output-copy menu. HTTP cells need no Android device. API endpoint actions and the Request module’s Shift+Enter menu offer **Add to PoC**, preserving the selected/generated or currently edited request without navigating away or sending it. Replace unresolved URL/path placeholders in Request before adding/running.

HTTP cells, the API page and CLI replay share `Workspace::send_api_request_with_timeout` and the same transport. Requests stay on their explicit target origin, redirects are not followed, Content-Length is recalculated, cancellation interrupts the request, and the cell’s timeout applies. Responses are bounded at 2 MiB; PoC run history retains at most 256 KiB of output with an explicit truncation marker and paged `read_poc_output` access. Binary bodies use base64. A completed HTTP exchange is transport success, not proof of exploitation; compare the returned evidence and a baseline.

```sh
f1 --project MyProject poc cell add --type http --title 'Baseline request' --file request.http
f1 --project MyProject poc run --cell 1
f1 ai profile set 'My AI' --execution-mode ask
f1 --project MyProject ai run-poc MyPoC --execution-mode auto --prompt 'Validate the saved steps and summarize observed results'
```

**Settings → AI Profiles → Execution** selects a saved profile’s policy. Existing profiles default to **Ask each time**. `/mode ask`, `/mode auto`, or `/mode default` overrides/follows it for the current AI panel; CLI/shell AI commands support `--execution-mode ask|auto`. Changes apply to subsequent tasks. The panel shows the active task’s mode; `/exit` and leaving the project clear its panel override.

In Ask mode, every AI execution displays the exact saved script or HTTP request and waits for Yes/No. Declining starts nothing. In Auto mode, the user explicitly authorizes enabled F1 execution and notebook-repair actions without those prompts; tool access, read-only profiles, revision/hash checks, bounds and cancellation still apply. AI still asks for missing inputs and honors save-only instructions. Native agent shell/filesystem operations remain routed through F1’s registered tools. Saved history records the mode, and progress reports automatic approvals.

AI can save and validate HTTP, Python, Bash, ADB and Frida cells while creating a PoC, inspect real output, repair an allowed notebook and rerun. `list_api_endpoints` and `read_api_request` provide existing API templates; `put_poc_cell`, `run_poc_cell` and `read_poc_output` use the same notebook APIs as manual TUI/CLI actions. Source evidence and execution results remain separate; the agent must report blockers and unverified hypotheses rather than invent success.

## Android Device settings

Open **Settings → Android Device** from the TUI (also available before opening a project).
The devices list comes from `adb devices -l`; select an authorized device with Enter.
Tab moves between the devices list, Frida controls, and SSL certificate controls.
`r` refreshes information; `a` restores automatic device selection. Jobs show progress
without blocking navigation. Esc requests cancellation; a system CA mount transaction
already in progress finishes its bounded commit before stopping.

The saved default applies to new device operations across projects, CLI, shell, and AI
execution APIs. Existing instrumentation and PoC runs keep their original device.
Selection precedence is `--device`, `ANDROID_SERIAL`, saved device, then the single
connected authorized device. Use a shell `context --device` override when appropriate.

```sh
f1 device list
f1 device use emulator-5554
f1 device info
f1 device use --clear
f1 --device emulator-5554 device frida status
f1 device frida install
f1 device frida install --server /path/to/extracted/frida-server
f1 device frida start
f1 device frida stop
f1 device certificate inspect /path/to/proxy-ca.pem
f1 device certificate install /path/to/proxy-ca.der --store user
f1 device certificate install /path/to/proxy-ca.cer --store system
```

These commands also work inside `f1 shell`; add `--json` for structured results.
The shared `android` core and `Workspace` device APIs do not depend on AI or TUI.

**Frida.** Install the host `frida-tools` CLI first, for example with
`pipx install frida-tools`. F1 reads `frida --version`, maps the selected device ABI,
and downloads the exact matching Android server from the official
[Frida releases](https://github.com/frida/frida/releases). The downloader bounds
response sizes, verifies the published SHA-256 digest when GitHub supplies one,
checks the ELF architecture, and checks the executable's version on the device
before replacing `/data/local/tmp/frida-server`. Install `xz` on the host for release
extraction. Downloads are available through the independent default
`device-download` Cargo feature; local server installation works without that feature.
`F1_FRIDA` selects a different host CLI executable; `F1_ADB` selects ADB.

Server replacement requires stopping a running server first. Starting requires
root adbd or `su -c`, and binds to device loopback (`127.0.0.1:27042`). F1 does not
disable SELinux or restart adbd as root. Stop targets only the PID and executable
recorded by F1; unmanaged servers must be stopped separately. See
[Frida's Android setup](https://frida.re/docs/android/) for device prerequisites.

**Certificates.** Choose a single public CA certificate (`.cer`, `.pem`, or `.der`)
with Basic Constraints `CA:TRUE`. Host OpenSSL normalizes PEM/DER, calculates the
legacy Android subject hash and SHA-256 fingerprint, and uses private temporary
files. Certificate bundles and private keys are rejected. The original file is
never changed.

User installation copies a DER certificate into the current Android user's
Downloads and opens Security settings. Complete **Encryption & credentials →
Install a certificate → CA certificate** on the device and select that file.
F1 reports this as **manual confirmation required**, rather than claiming a silent
install. A user CA is only trusted by apps whose network security configuration
allows it.

System installation requires root and device `nsenter`. It preserves the existing
CA store, adds only the selected certificate under a collision-safe `hash.N` name,
and bind-mounts a prepared store into init/zygote and existing app mount namespaces.
Android 14+ uses the Conscrypt APEX store; older versions use the system CA directory.
Live namespace failures are reported as a partial installation. The backing
`/data/local/tmp/f1-ca-store.*` directory must remain while mounted. **Reboot removes
the overlay**; restart applications that have cached trust settings. OEM/SELinux
policies may reject these root operations. A system CA does not bypass certificate
pinning.

Device selection is stored in `android-device.json` beside the project index.
No device is modified merely by opening Settings or refreshing information.
`tests/android_settings_terminal.py` exercises these workflows using mock ADB and
synthetic certificates, without connecting to a real device.
