//! Stable operation IDs and their existing dispatch keys. Business operations stay in their handlers.
use super::Key;
use std::sync::LazyLock;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum Context {
    Projects,
    Create,
    Profiles,
    Skills,
    Shortcuts,
    StaticInfo,
    Components,
    Details,
    Permissions,
    Files,
    Code,
    Traffic,
    Builtins,
    Script,
    Output,
    Component,
    Intent,
    Functions,
    DeviceFiles,
    DevicePreview,
    Memory,
    ApiTable,
    ApiSource,
    ApiRequest,
    ApiResponse,
    Poc,
    PocOutput,
    AiPrompt,
    AiHistory,
    Logcat,
    Modal,
    ProfileEdit,
    Vulnerabilities,
    Webviews,
    AndroidDevice,
}
impl Context {
    pub const ALL: [Self; 35] = [
        Self::Projects,
        Self::Create,
        Self::Profiles,
        Self::Skills,
        Self::Shortcuts,
        Self::StaticInfo,
        Self::Components,
        Self::Details,
        Self::Permissions,
        Self::Files,
        Self::Code,
        Self::Traffic,
        Self::Builtins,
        Self::Script,
        Self::Output,
        Self::Component,
        Self::Intent,
        Self::Functions,
        Self::DeviceFiles,
        Self::DevicePreview,
        Self::Memory,
        Self::ApiTable,
        Self::ApiSource,
        Self::ApiRequest,
        Self::ApiResponse,
        Self::Poc,
        Self::PocOutput,
        Self::AiPrompt,
        Self::AiHistory,
        Self::Logcat,
        Self::Modal,
        Self::ProfileEdit,
        Self::Vulnerabilities,
        Self::Webviews,
        Self::AndroidDevice,
    ];
    pub fn bit(self) -> u64 {
        1 << self as u8
    }
}
pub struct Operation {
    pub id: &'static str,
    pub label: &'static str,
    pub group: &'static str,
    pub contexts: u64,
    pub typing: bool,
    pub defaults: Vec<Key>,
}
impl Operation {
    pub fn active(&self, context: Context, typing: bool) -> bool {
        self.contexts & context.bit() != 0 && (!typing || self.typing)
    }
}
fn mask(contexts: &[Context]) -> u64 {
    contexts.iter().fold(0, |m, c| m | c.bit())
}
pub static OPERATIONS: LazyLock<Vec<Operation>> = LazyLock::new(|| {
    use Context::*;
    let all = &Context::ALL[..];
    let pages = &[
        Profiles,
        Skills,
        Shortcuts,
        AndroidDevice,
        StaticInfo,
        Components,
        Details,
        Permissions,
        Files,
        Code,
        Traffic,
        Builtins,
        Script,
        Output,
        Component,
        Intent,
        Functions,
        DeviceFiles,
        DevicePreview,
        Memory,
        ApiTable,
        ApiSource,
        ApiRequest,
        ApiResponse,
        Vulnerabilities,
        Webviews,
        Poc,
        PocOutput,
    ][..];
    let search = &[
        Projects,
        StaticInfo,
        Components,
        Details,
        Permissions,
        Files,
        Code,
        Traffic,
        Builtins,
        Script,
        Output,
        Component,
        Intent,
        Functions,
        DeviceFiles,
        DevicePreview,
        Memory,
    ][..];
    let mut operations = Vec::new();
    macro_rules! op { ($id:expr,$label:expr,$group:expr,$contexts:expr,$typing:expr,$($key:expr),+) => {
        operations.push(Operation{id:$id,label:$label,group:$group,contexts:mask($contexts),typing:$typing,defaults:vec![$(Key::parse($key).expect("valid default shortcut")),+]});
    } }
    op!("ai.toggle", "Show/hide AI", "Application", all, true, "F8");
    op!("ai.focus", "Focus AI", "Application", all, true, "F9");
    op!(
        "logcat.toggle",
        "Show/hide Logcat",
        "Application",
        all,
        true,
        "F2"
    );
    op!(
        "logcat.focus",
        "Focus Logcat/page",
        "Application",
        all,
        true,
        "F3"
    );
    op!(
        "app.interrupt",
        "Quit / cancel active AI",
        "Application",
        all,
        true,
        "Ctrl+c"
    );
    op!(
        "app.quit",
        "Quit application",
        "Navigation",
        pages,
        false,
        "q"
    );
    op!(
        "navigation.menu",
        "Navigation menu",
        "Navigation",
        pages,
        false,
        "m",
        "F10"
    );
    op!(
        "navigation.projects",
        "Project menu",
        "Navigation",
        pages,
        false,
        "p"
    );
    op!(
        "project.import",
        "Import APKs",
        "Navigation",
        &[
            StaticInfo,
            Components,
            Details,
            Permissions,
            Files,
            Code,
            DeviceFiles,
            DevicePreview,
            Memory
        ],
        false,
        "i"
    );
    for (id, label, key) in [
        ("page.static", "Static page", "1"),
        ("page.decompiler", "Decompiler page", "2"),
        ("page.dynamic", "Dynamic page", "3"),
        ("page.device", "Device page", "4"),
        ("page.api", "API page", "5"),
        ("page.vulnerabilities", "Vulnerabilities page", "6"),
        ("page.poc", "PoC page", "7"),
        ("page.settings", "Settings page", "8"),
    ] {
        op!(id, label, "Navigation", pages, false, key);
    }
    op!(
        "project.new",
        "New project",
        "Projects",
        &[Projects],
        false,
        "n"
    );
    op!(
        "project.delete",
        "Delete project",
        "Projects",
        &[Projects],
        false,
        "d",
        "Delete"
    );
    op!(
        "project.refresh",
        "Refresh projects",
        "Projects",
        &[Projects],
        false,
        "r"
    );
    op!(
        "project.settings",
        "Open Settings",
        "Projects",
        &[Projects],
        false,
        "s",
        "F4"
    );
    op!(
        "project.quit",
        "Quit from projects",
        "Projects",
        &[Projects],
        false,
        "q"
    );
    op!(
        "project.create",
        "Create project",
        "Projects",
        &[Create],
        true,
        "Ctrl+s"
    );
    op!(
        "search.local",
        "Search current module",
        "Search",
        search,
        false,
        "/"
    );
    op!(
        "search.global",
        "Global / CodeShare search",
        "Search",
        &[
            StaticInfo,
            Components,
            Details,
            Permissions,
            Webviews,
            Files,
            Code,
            Traffic,
            Builtins,
            Script,
            Output,
            Component,
            Intent,
            Functions,
            DeviceFiles,
            DevicePreview,
            Memory
        ],
        false,
        "?"
    );
    op!(
        "search.next",
        "Next match",
        "Search",
        &[
            StaticInfo,
            Components,
            Details,
            Permissions,
            Files,
            Code,
            DeviceFiles,
            DevicePreview
        ],
        false,
        "n"
    );
    op!(
        "search.previous",
        "Previous match",
        "Search",
        &[
            StaticInfo,
            Components,
            Details,
            Permissions,
            Files,
            Code,
            DeviceFiles,
            DevicePreview
        ],
        false,
        "N"
    );
    op!(
        "table.sort",
        "Sort table",
        "Static",
        &[Components, Permissions],
        false,
        "s"
    );
    op!(
        "table.filter",
        "Filter table",
        "Static",
        &[Components, Permissions],
        false,
        "f"
    );
    op!(
        "decompiler.rebuild",
        "Re-decompile with JADX",
        "Decompiler",
        &[Files, Code],
        false,
        "r",
        "R"
    );
    op!(
        "decompiler.close",
        "Close open file",
        "Decompiler",
        &[Files, Code],
        false,
        "x"
    );
    op!(
        "decompiler.previous",
        "Previous open file",
        "Decompiler",
        &[Files, Code],
        false,
        "["
    );
    op!(
        "decompiler.next",
        "Next open file",
        "Decompiler",
        &[Files, Code],
        false,
        "]"
    );
    op!(
        "symbol.rename",
        "Rename symbol",
        "Decompiler",
        &[Code],
        false,
        "F6"
    );
    op!(
        "ai.deobfuscate",
        "AI de-obfuscation",
        "Analysis",
        &[
            StaticInfo,
            Components,
            Details,
            Permissions,
            Files,
            Code,
            Traffic,
            Builtins,
            Script,
            Output,
            Component,
            Intent,
            Functions,
            DeviceFiles,
            DevicePreview,
            Memory,
            ApiTable,
            ApiSource,
            ApiRequest,
            ApiResponse,
            Poc,
            PocOutput
        ],
        true,
        "F7"
    );
    for (id, label, key) in [
        ("code.select", "Select code", "v"),
        ("code.select_lines", "Select lines", "V"),
        ("code.annotate", "Highlight / selection actions", "a"),
        ("code.annotations", "List annotations", "A"),
        ("code.undo_annotation", "Undo annotation", "u"),
        ("code.copy", "Copy code", "y"),
    ] {
        op!(
            id,
            label,
            "Code selection",
            if matches!(id, "code.annotations" | "code.undo_annotation") {
                &[Code][..]
            } else {
                &[Code, Script][..]
            },
            false,
            key
        );
    }
    op!(
        "code.select_all",
        "Select all code",
        "Code selection",
        &[Code, Script],
        false,
        "Ctrl+a"
    );
    op!(
        "dynamic.run",
        "Run Frida",
        "Dynamic",
        &[
            Traffic, Builtins, Script, Output, Component, Intent, Functions
        ],
        true,
        "F5"
    );
    op!(
        "dynamic.stop",
        "Stop Frida",
        "Dynamic",
        &[
            Traffic, Builtins, Script, Output, Component, Intent, Functions
        ],
        true,
        "F6"
    );
    op!(
        "dynamic.save",
        "Save dynamic workspace",
        "Dynamic",
        &[
            Traffic, Builtins, Script, Output, Component, Intent, Functions
        ],
        true,
        "Ctrl+s"
    );
    op!(
        "dynamic.new_script",
        "New Frida script",
        "Dynamic",
        &[
            Traffic, Builtins, Script, Output, Component, Intent, Functions
        ],
        true,
        "Ctrl+n"
    );
    op!(
        "dynamic.reload",
        "Reload dynamic workspace",
        "Dynamic",
        &[
            Traffic, Builtins, Script, Output, Component, Intent, Functions
        ],
        false,
        "r"
    );
    op!(
        "dynamic.close",
        "Close component tab",
        "Dynamic",
        &[
            Traffic, Builtins, Script, Output, Component, Intent, Functions
        ],
        false,
        "x"
    );
    op!(
        "dynamic.previous_tab",
        "Previous dynamic tab",
        "Dynamic",
        &[
            Traffic, Builtins, Script, Output, Component, Intent, Functions
        ],
        false,
        "Alt+Left"
    );
    op!(
        "dynamic.next_tab",
        "Next dynamic tab",
        "Dynamic",
        &[
            Traffic, Builtins, Script, Output, Component, Intent, Functions
        ],
        false,
        "Alt+Right"
    );
    op!(
        "proxy.start",
        "Start proxy",
        "Dynamic",
        &[Traffic],
        false,
        "s"
    );
    op!(
        "proxy.stop",
        "Stop proxy",
        "Dynamic",
        &[Traffic],
        false,
        "d"
    );
    op!(
        "script.toggle",
        "Enable/disable script",
        "Frida editor",
        &[Script],
        false,
        "t"
    );
    op!(
        "script.spawn",
        "Toggle spawn/attach",
        "Frida editor",
        &[Script],
        false,
        "s"
    );
    op!(
        "script.delete",
        "Delete script",
        "Frida editor",
        &[Script],
        false,
        "d"
    );
    op!(
        "script.edit",
        "Edit script",
        "Frida editor",
        &[Script],
        false,
        "e"
    );
    op!(
        "script.previous",
        "Previous script",
        "Frida editor",
        &[
            Traffic, Builtins, Script, Output, Component, Intent, Functions
        ],
        false,
        "["
    );
    op!(
        "script.next",
        "Next script",
        "Frida editor",
        &[
            Traffic, Builtins, Script, Output, Component, Intent, Functions
        ],
        false,
        "]"
    );
    op!(
        "output.clear",
        "Clear dynamic output",
        "Dynamic",
        &[Output],
        false,
        "c"
    );
    op!(
        "device.refresh",
        "Reconnect device files",
        "Device",
        &[DeviceFiles, DevicePreview],
        false,
        "r"
    );
    op!(
        "memory.edit",
        "Edit scan string",
        "Memory scanner",
        &[Memory],
        false,
        "e"
    );
    op!(
        "memory.scan",
        "Scan memory",
        "Memory scanner",
        &[Memory],
        false,
        "s"
    );
    op!(
        "memory.encoding",
        "Cycle scan encoding",
        "Memory scanner",
        &[Memory],
        false,
        "b"
    );
    for (id, label, key) in [
        ("api.scan", "Rescan endpoints", "r"),
        ("api.add", "Add endpoint", "n"),
        ("api.edit", "Edit endpoint", "e"),
        ("api.delete", "Remove endpoint", "d"),
        ("api.search", "Search endpoints", "/"),
        ("api.sort", "Sort endpoints", "s"),
        ("api.filter", "Filter endpoints", "f"),
    ] {
        op!(
            id,
            label,
            "API",
            if matches!(id, "api.scan" | "api.edit") {
                &[ApiTable, ApiSource, ApiResponse][..]
            } else {
                &[ApiTable, ApiSource, ApiRequest, ApiResponse][..]
            },
            false,
            key
        );
    }
    op!(
        "request.edit",
        "Edit raw request",
        "API",
        &[ApiRequest],
        false,
        "e"
    );
    op!(
        "poc.run",
        "Run selected cell",
        "PoC",
        &[Poc, PocOutput],
        true,
        "F5"
    );
    op!("poc.stop", "Stop PoC", "PoC", &[Poc, PocOutput], true, "F6");
    op!(
        "poc.save",
        "Save PoC",
        "PoC",
        &[Poc, PocOutput],
        true,
        "Ctrl+s"
    );
    for (id, label, key) in [
        ("poc.ai", "Edit PoC with AI", "i"),
        ("poc.new", "New notebook", "n"),
        ("poc.add", "Add cell", "a"),
        ("poc.edit", "Edit cell", "e"),
        ("poc.rename", "Rename notebook", "r"),
        ("poc.package", "Choose APK", "P"),
        ("poc.settings", "Cell settings", "t"),
        ("poc.delete", "Delete cell", "d"),
        ("poc.close", "Close notebook", "x"),
        ("poc.previous", "Previous notebook", "["),
        ("poc.next", "Next notebook", "]"),
        ("poc.search", "Search notebook", "/"),
        ("poc.export", "Export notebook", "E"),
    ] {
        op!(id, label, "PoC", &[Poc, PocOutput], false, key);
    }
    op!(
        "poc.down",
        "Move cell down",
        "PoC",
        &[Poc, PocOutput],
        false,
        "j",
        "J"
    );
    op!(
        "poc.up",
        "Move cell up",
        "PoC",
        &[Poc, PocOutput],
        false,
        "k",
        "K"
    );
    for (id, label, key) in [
        ("logcat.filter", "Edit Logcat filter", "/"),
        ("logcat.level", "Logcat severity", "l"),
        ("logcat.pause", "Pause/resume Logcat", "p"),
        ("logcat.clear", "Clear local Logcat", "c"),
        ("logcat.follow", "Follow Logcat", "f"),
        ("logcat.restart", "Reconnect Logcat", "r"),
    ] {
        op!(id, label, "Logcat", &[Logcat], false, key);
    }
    for (id, label, key) in [
        ("settings.new", "New AI profile", "n"),
        ("settings.edit", "Edit AI profile", "e"),
        ("settings.default", "Default AI profile", "u"),
        ("settings.delete", "Remove AI profile", "d"),
        ("settings.key", "Set API key", "k"),
        ("settings.clear_key", "Clear API key", "D"),
        ("settings.check", "Check credentials", "c"),
        ("settings.reload", "Reload profiles", "r"),
    ] {
        op!(id, label, "AI Settings", &[Profiles], false, key);
    }
    op!(
        "settings.save",
        "Save AI profile",
        "AI Settings",
        &[ProfileEdit],
        true,
        "Ctrl+s"
    );
    op!(
        "settings.section",
        "Switch profiles/skills",
        "AI Settings",
        &[Profiles, Skills],
        false,
        "s"
    );
    for (id, label, key) in [
        ("skills.install", "Install skill", "i"),
        ("skills.delete", "Remove skill", "d"),
        ("skills.reload", "Reload skills", "r"),
    ] {
        op!(id, label, "Skills", &[Skills], false, key);
    }
    op!(
        "code.remove_annotation",
        "Remove cursor highlight",
        "Decompiler",
        &[Code],
        false,
        "d"
    );
    op!(
        "api.ai",
        "Find endpoints with AI",
        "API",
        &[ApiTable, ApiSource, ApiRequest, ApiResponse],
        false,
        "a"
    );
    op!(
        "api.cancel",
        "Cancel API scan",
        "API",
        &[ApiTable, ApiSource, ApiRequest, ApiResponse],
        false,
        "c"
    );
    op!(
        "request.send",
        "Send API request",
        "API",
        &[ApiTable, ApiSource, ApiRequest, ApiResponse],
        true,
        "F5",
        "Ctrl+Enter"
    );
    op!(
        "request.target",
        "Edit request target",
        "API",
        &[ApiRequest],
        false,
        "t"
    );
    op!(
        "request.reset",
        "Reset request from endpoint",
        "API",
        &[ApiRequest],
        false,
        "r"
    );
    op!(
        "functions.enumerate",
        "Enumerate component functions",
        "Dynamic",
        &[Component, Intent, Functions, Script, Output],
        false,
        "E"
    );
    op!(
        "intent.choices",
        "Intent action/category choices",
        "Dynamic",
        &[Intent],
        true,
        "F4"
    );
    op!(
        "ai.new",
        "New AI conversation",
        "AI panel",
        &[AiPrompt, AiHistory],
        true,
        "Ctrl+l"
    );
    op!(
        "ai.cancel",
        "Cancel AI task",
        "AI panel",
        &[AiPrompt, AiHistory],
        true,
        "Ctrl+x"
    );
    op!(
        "ai.copy",
        "Copy AI answer",
        "AI panel",
        &[AiHistory],
        false,
        "y"
    );
    op!(
        "ai.tools",
        "Toggle AI tools",
        "AI panel",
        &[AiHistory],
        false,
        "t"
    );
    op!(
        "ai.detach",
        "Detach selected code",
        "AI panel",
        &[AiHistory],
        false,
        "d"
    );
    op!(
        "definition.toggle",
        "Toggle symbol navigation",
        "Decompiler",
        &[Code],
        false,
        "Ctrl+g"
    );
    op!(
        "definition.open",
        "Go to symbol definition",
        "Decompiler",
        &[Code],
        false,
        "Ctrl+Enter"
    );
    op!(
        "definition.back",
        "Previous code location",
        "Decompiler",
        &[Code],
        false,
        "Alt+Left"
    );
    op!(
        "definition.forward",
        "Next code location",
        "Decompiler",
        &[Code],
        false,
        "Alt+Right"
    );
    // Numbered editor tabs retain their established Shift+number defaults.
    for (n, symbol) in "!@#$%^&*(".chars().enumerate() {
        let id = [
            "buffer.1", "buffer.2", "buffer.3", "buffer.4", "buffer.5", "buffer.6", "buffer.7",
            "buffer.8", "buffer.9",
        ][n];
        let label = [
            "Open tab 1",
            "Open tab 2",
            "Open tab 3",
            "Open tab 4",
            "Open tab 5",
            "Open tab 6",
            "Open tab 7",
            "Open tab 8",
            "Open tab 9",
        ][n];
        let key = symbol.to_string();
        op!(
            id,
            label,
            "Editor tabs",
            &[
                Files, Code, Traffic, Builtins, Script, Output, Component, Intent, Functions, Poc,
                PocOutput
            ],
            false,
            &key
        );
    }
    for (id, alias) in [
        ("api.scan", "R"),
        ("poc.delete", "Delete"),
        ("poc.run", "Ctrl+Enter"),
    ] {
        operations
            .iter_mut()
            .find(|o| o.id == id)
            .unwrap()
            .defaults
            .push(Key::parse(alias).unwrap());
    }
    op!(
        "vulnerabilities.search",
        "Filter findings",
        "Vulnerabilities",
        &[Vulnerabilities],
        false,
        "/"
    );
    op!(
        "vulnerabilities.reload",
        "Reload findings",
        "Vulnerabilities",
        &[Vulnerabilities],
        false,
        "r"
    );
    op!(
        "vulnerabilities.evidence",
        "Open evidence",
        "Vulnerabilities",
        &[Vulnerabilities],
        false,
        "Enter"
    );
    op!(
        "device.sqlite.previous",
        "Previous SQLite table",
        "Device",
        &[DevicePreview],
        false,
        "["
    );
    op!(
        "device.sqlite.next",
        "Next SQLite table",
        "Device",
        &[DevicePreview],
        false,
        "]"
    );
    op!(
        "webviews.search",
        "Search WebViews",
        "WebViews",
        &[Webviews],
        false,
        "/"
    );
    op!(
        "webviews.rescan",
        "Rescan WebViews",
        "WebViews",
        &[Webviews],
        false,
        "r"
    );
    op!(
        "webviews.open",
        "Open WebView source",
        "WebViews",
        &[Webviews],
        false,
        "Enter"
    );
    op!(
        "webviews.cancel",
        "Cancel WebView scan",
        "WebViews",
        &[Webviews],
        false,
        "c"
    );
    op!(
        "android.refresh",
        "Refresh devices and versions",
        "Android Device",
        &[AndroidDevice],
        false,
        "r"
    );
    op!(
        "android.automatic",
        "Use automatic device selection",
        "Android Device",
        &[AndroidDevice],
        false,
        "a"
    );
    operations
});
