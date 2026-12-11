mod vulnerability_args;
pub use vulnerability_args::VulnerabilityCommand;
mod commands;
pub mod output;
pub mod run;
use clap::{Args, CommandFactory, Parser, Subcommand, ValueEnum};
use std::path::PathBuf;
#[derive(Parser, Debug)]
#[command(name="f1",version,about="Android security testing workspace — terminal UI, commands and interactive shell",long_about=None)]
pub struct Invocation {
    /// Project name or directory; defaults to current project directory, then last-used project
    #[arg(short = 'p', long, global = true, env = "F1_PROJECT")]
    pub project: Option<String>,
    /// Application package within the project
    #[arg(short = 'a', long, global = true, env = "F1_PACKAGE")]
    pub package: Option<String>,
    /// ADB serial (otherwise ANDROID_SERIAL, saved device, or the single authorized device)
    #[arg(short = 's', long, global = true)]
    pub device: Option<String>,
    /// Emit JSON (NDJSON for streaming commands)
    #[arg(long, global = true)]
    pub json: bool,
    /// Suppress progress and informational messages on stderr
    #[arg(short = 'q', long, global = true)]
    pub quiet: bool,
    /// Disable terminal colors (also honors NO_COLOR and redirected stdout)
    #[arg(long, global = true)]
    pub no_color: bool,
    /// Copy the final result (or --field value) to the clipboard instead of stdout
    #[arg(long, global = true)]
    pub copy: bool,
    #[command(subcommand)]
    pub command: Option<Command>,
}
#[derive(Subcommand, Debug)]
pub enum Command {
    /// Saved source-backed vulnerability findings and application scans
    #[command(subcommand, visible_alias = "vuln")]
    Vulnerability(VulnerabilityCommand),
    /// Offline API inventory: discover Retrofit endpoints and manage manual findings
    #[command(subcommand)]
    Api(ApiCommand),
    /// Contextual AI analysis, conversations, profiles, and credentials
    #[command(subcommand)]
    Ai(AiCommand),
    /// Create, edit, run and export project PoC notebooks
    #[command(subcommand)]
    Poc(PocCommand),
    /// Save portable Markdown evidence under the selected project's Report/Data
    #[command(subcommand)]
    Report(ReportCommand),
    /// Launch the full-screen terminal UI
    #[cfg(feature = "tui")]
    Tui,
    /// Enter an interactive command session
    #[cfg(feature = "shell")]
    Shell(ShellArgs),
    /// Create, discover, select, and manage projects
    #[command(subcommand)]
    Project(ProjectCommand),
    /// Manage APKs and run install, launch, or hash-report actions
    #[command(subcommand)]
    Apk(ApkCommand),
    /// Refresh application, hash, component and permission metadata
    #[command(subcommand)]
    Analyze(AnalyzeCommand),
    /// Run JADX, browse/read/edit source, and manage persisted open files
    #[command(subcommand)]
    Decompile(DecompileCommand),
    /// Display saved static analysis modules
    #[command(subcommand)]
    Show(ShowCommand),
    /// Search source files, filenames, or saved annotations
    Search {
        query: String,
        #[arg(long)]
        names: bool,
    },
    /// Add, inspect, edit, remove, and undo code annotations
    #[command(subcommand)]
    Annotation(AnnotationCommand),
    /// Inspect an authorized Android device's application data
    #[command(subcommand)]
    Device(DeviceCommand),
    /// Scan the selected running application's memory through Frida
    #[command(subcommand)]
    Memory(MemoryCommand),
    /// Dynamic workspaces, proxy routing and Frida instrumentation
    #[command(subcommand)]
    Dynamic(DynamicCommand),
    /// Stream or snapshot device Logcat with the TUI's filter language
    Logcat(LogcatArgs),
    /// Report host tool availability without installing anything
    Doctor,
    /// Generate shell completion code
    Completions {
        #[arg(value_enum)]
        shell: clap_complete::Shell,
    },
    /// Compatibility alias for apk add
    #[command(hide = true)]
    ImportApk {
        project: PathBuf,
        #[arg(required = true)]
        apks: Vec<PathBuf>,
    },
    /// Compatibility alias for analyze static --all
    #[command(hide = true)]
    AnalyzeStatic { project: PathBuf },
    /// Compatibility alias for device check
    #[command(hide = true)]
    DeviceCheck { package: String },
}
#[derive(Subcommand, Debug)]
pub enum ProjectCommand {
    /// Create NAME under --path (a parent directory, defaults to ~/F1Projects)
    Create {
        #[arg(long)]
        name: String,
        #[arg(long = "apk", value_name = "FILE")]
        apks: Vec<PathBuf>,
        #[arg(long)]
        path: Option<PathBuf>,
    },
    List,
    Show {
        target: Option<String>,
    },
    /// Select the last-used project for later commands and the TUI
    Use {
        target: String,
    },
    /// Enter this project in the interactive command shell
    #[cfg(feature = "shell")]
    Open {
        target: Option<String>,
    },
    /// Register an existing project directory (also restores a removed registration)
    Register {
        path: PathBuf,
    },
    /// Rename the display name without moving its directory
    Rename {
        target: String,
        #[arg(long)]
        name: String,
    },
    /// Unregister a project; files remain unless --delete-files is explicitly passed
    Remove {
        target: String,
        #[arg(long)]
        delete_files: bool,
        #[arg(short = 'y', long)]
        yes: bool,
    },
    /// Upgrade a legacy project layout
    Upgrade {
        target: Option<String>,
    },
}
#[derive(Subcommand, Debug)]
pub enum ApkCommand {
    List,
    /// Select an application for later commands and interfaces
    Use {
        package: String,
    },
    Add {
        #[arg(long = "apk", required = true)]
        apks: Vec<PathBuf>,
    },
    /// Install the selected APK with byte-transfer progress
    Install,
    /// Uninstall the selected package; optionally preserve its data/cache
    Uninstall {
        #[arg(long, conflicts_with = "delete_data")]
        keep_data: bool,
        #[arg(long, conflicts_with = "keep_data")]
        delete_data: bool,
    },
    /// Launch the saved launcher or an explicit activity on Android
    Launch {
        #[arg(long)]
        activity: Option<String>,
        /// Launch an exported activity, service, receiver or provider with default parameters
        #[arg(long, conflicts_with = "activity")]
        component: Option<String>,
    },
    /// Print a VirusTotal URL; --open also launches the browser (never uploads an APK)
    Virustotal {
        #[arg(long, value_enum, default_value = "sha256")]
        hash: HashKind,
        #[arg(long)]
        open: bool,
    },
}
#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum HashKind {
    Md5,
    Sha1,
    Sha256,
}
#[derive(Subcommand, Debug)]
pub enum AnalyzeCommand {
    /// Parse Java/Kotlin and XML layouts to detect framework/custom WebViews; no AI
    Webviews,
    Static {
        #[arg(long)]
        all: bool,
    },
    All {
        #[arg(long)]
        all: bool,
    },
}
#[derive(Subcommand, Debug)]
pub enum DecompileCommand {
    /// Resolve the exact declaration under a source cursor (1-based Unicode coordinates)
    Definition {
        file: PathBuf,
        #[arg(long)]
        line: usize,
        #[arg(long)]
        column: usize,
        #[arg(long)]
        source_hash: Option<String>,
        /// Also keep the destination open in the editor session
        #[arg(long)]
        open: bool,
    },
    /// Resolve symbols and references using JADX metadata (1-based Unicode coordinates)
    Symbols {
        file: PathBuf,
    },
    /// Rename the symbol under a source cursor; an empty --name resets its alias
    Rename {
        file: PathBuf,
        #[arg(long)]
        line: usize,
        #[arg(long)]
        column: usize,
        #[arg(long)]
        name: String,
        /// Reject stale source versions (returned by symbols or view --json)
        #[arg(long)]
        source_hash: Option<String>,
    },
    /// List persisted JADX user aliases
    Renames,
    Run {
        #[arg(long)]
        all: bool,
    },
    Files,
    View {
        file: PathBuf,
        #[arg(short = 'n', long)]
        number: bool,
        #[arg(long)]
        line: Option<usize>,
        #[arg(long)]
        end_line: Option<usize>,
    },
    Edit {
        file: PathBuf,
    },
    /// Keep a file open in the persisted editor session
    Open {
        file: PathBuf,
        #[arg(long, default_value_t = 1)]
        line: usize,
        #[arg(long, default_value_t = 1)]
        column: usize,
    },
    Close {
        file: PathBuf,
    },
    #[command(subcommand)]
    Tabs(TabsCommand),
}
#[derive(Subcommand, Debug)]
pub enum TabsCommand {
    List,
    Use { file: PathBuf },
    Close { file: PathBuf },
}
#[derive(Args, Debug)]
pub struct FieldArgs {
    /// Return one JSON property (for example package, SHA-256, or launcher)
    #[arg(long)]
    pub field: Option<String>,
}
#[derive(Subcommand, Debug)]
pub enum ShowCommand {
    /// Show the saved, source-backed WebView inventory and scan coverage
    Webviews,
    App(FieldArgs),
    File(FieldArgs),
    Components {
        #[arg(long = "type",value_parser=["activity","activity-alias","service","receiver","provider"])]
        kind: Option<String>,
        #[arg(long,num_args=0..=1,default_missing_value="true")]
        exported: Option<bool>,
    },
    Component {
        name: String,
    },
    Permissions {
        #[arg(long)]
        status: Option<String>,
    },
    Permission {
        name: String,
    },
    /// Save the decoded application icon as a PNG
    Icon {
        #[arg(short, long)]
        output: PathBuf,
    },
}
#[derive(Args, Debug)]
pub struct RangeArgs {
    #[arg(long, default_value_t = 1)]
    pub start_line: usize,
    #[arg(long)]
    pub end_line: Option<usize>,
    #[arg(long, default_value_t = 1)]
    pub start_column: usize,
    /// Exclusive 1-based end column; omit to include the entire end line
    #[arg(long)]
    pub end_column: Option<usize>,
}
#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum Category {
    NeedsReview,
    AnalyzedSafe,
    PotentialIssue,
    Vulnerability,
    Todo,
    Interesting,
}
impl From<Category> for f1tool::annotations::Category {
    fn from(c: Category) -> Self {
        use f1tool::annotations::Category as A;
        match c {
            Category::NeedsReview => A::NeedsReview,
            Category::AnalyzedSafe => A::AnalyzedSafe,
            Category::PotentialIssue => A::PotentialIssue,
            Category::Vulnerability => A::Vulnerability,
            Category::Todo => A::Todo,
            Category::Interesting => A::Interesting,
        }
    }
}
#[derive(Subcommand, Debug)]
pub enum AnnotationCommand {
    List {
        #[arg(long)]
        file: Option<PathBuf>,
        #[arg(long)]
        filter: Option<String>,
    },
    Show {
        #[arg(long)]
        file: PathBuf,
        id: u64,
    },
    Add {
        #[arg(long)]
        file: PathBuf,
        #[arg(long, value_enum)]
        category: Category,
        #[command(flatten)]
        range: RangeArgs,
        #[arg(long, default_value = "")]
        description: String,
    },
    Edit {
        #[arg(long)]
        file: PathBuf,
        id: u64,
        #[arg(long, value_enum)]
        category: Option<Category>,
        #[arg(long)]
        description: Option<String>,
    },
    Remove {
        #[arg(long)]
        file: PathBuf,
        id: u64,
    },
    Undo {
        #[arg(long)]
        file: PathBuf,
    },
}
#[derive(Subcommand, Debug)]
pub enum DeviceCommand {
    /// Persist the default pentest device; --clear restores automatic selection
    Use {
        #[arg(required_unless_present = "clear", conflicts_with = "clear")]
        serial: Option<String>,
        #[arg(long)]
        clear: bool,
    },
    /// Device model, Android version, ABI and root availability
    Info,
    /// Matching Frida server installation and lifecycle
    #[command(subcommand)]
    Frida(DeviceFrida),
    /// Inspect or install a public CA certificate
    #[command(subcommand)]
    Certificate(DeviceCertificate),
    /// Inspect a read-only local SQLite snapshot, including WAL when available
    Sqlite {
        path: String,
        #[arg(long)]
        table: Option<String>,
        #[arg(long, default_value_t = 0)]
        offset: usize,
    },
    List,
    Check,
    Ls {
        path: Option<String>,
    },
    Cat {
        path: String,
    },
    Search {
        query: String,
        #[arg(long)]
        names: bool,
    },
}
#[derive(Subcommand, Debug)]
pub enum DeviceFrida {
    Status,
    /// Download the official matching server, or install an extracted local ELF
    Install {
        #[arg(long)]
        server: Option<PathBuf>,
    },
    Start,
    Stop,
}
#[derive(Subcommand, Debug)]
pub enum DeviceCertificate {
    Inspect {
        file: PathBuf,
    },
    Install {
        file: PathBuf,
        #[arg(long, value_enum, default_value = "user")]
        store: CertificateStore,
    },
}
#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum CertificateStore {
    User,
    System,
}
#[derive(Subcommand, Debug)]
pub enum MemoryCommand {
    Scan {
        #[arg(long)]
        text: String,
        #[arg(long, value_enum, default_value = "both")]
        encoding: Encoding,
    },
}
#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum Encoding {
    Both,
    Utf8,
    Utf16le,
}
#[derive(Args, Debug)]
pub struct LogcatArgs {
    /// Read a finite snapshot instead of following the stream
    #[arg(short = 'd', long)]
    pub dump: bool,
    #[arg(long, default_value_t = 500)]
    pub tail: usize,
    #[arg(long, value_enum, default_value = "verbose")]
    pub level: Level,
    #[arg(long, default_value = "")]
    pub filter: String,
    /// Stop after N matching entries
    #[arg(long)]
    pub count: Option<usize>,
    /// Stop after this many seconds
    #[arg(long)]
    pub duration: Option<u64>,
}
#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum Level {
    Verbose,
    Debug,
    Info,
    Warn,
    Error,
    Assert,
}
#[cfg(feature = "shell")]
#[derive(Args, Debug, Default)]
pub struct ShellArgs {
    /// Persist command history (otherwise history lasts for this session only)
    #[arg(long)]
    pub history: bool,
    /// Run a command without a prompt; repeat for a sequence of commands
    #[arg(short = 'c', long = "command", allow_hyphen_values = true)]
    pub commands: Vec<String>,
}

pub fn completion(shell: clap_complete::Shell) {
    let mut command = Invocation::command();
    clap_complete::generate(shell, &mut command, "f1", &mut std::io::stdout());
}

pub fn broken_pipe(error: &anyhow::Error) -> bool {
    error.chain().any(|e| {
        e.downcast_ref::<std::io::Error>()
            .is_some_and(|e| e.kind() == std::io::ErrorKind::BrokenPipe)
    })
}

/// Common command error presentation and conventional status for both hosts.
pub fn report_error(error: &anyhow::Error) -> u8 {
    report_error_colored(error, output::error_colors())
}
pub fn report_error_colored(error: &anyhow::Error, colored: bool) -> u8 {
    if let Some(parse) = error.chain().find_map(|e| e.downcast_ref::<clap::Error>()) {
        let _ = parse.print();
        return 2;
    }
    use std::io::IsTerminal;
    eprintln!(
        "{} {error:#}",
        output::paint(colored && std::io::stderr().is_terminal(), "31", "error:")
    );
    if run::interrupted() {
        return 130;
    }
    #[cfg(feature = "shell")]
    if error
        .chain()
        .any(|e| e.downcast_ref::<shell_words::ParseError>().is_some())
    {
        return 2;
    }
    1
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn command_tree_is_consistent() {
        Invocation::command().debug_assert();
    }
    #[test]
    fn parses_repeat_apks_and_global_options() {
        let cli = Invocation::try_parse_from([
            "f1",
            "project",
            "create",
            "--name",
            "FirstProject",
            "--apk",
            "a.apk",
            "--apk",
            "b.apk",
            "--json",
            "--path",
            "/tmp/workspaces",
        ])
        .unwrap();
        assert!(cli.json);
        assert!(
            matches!(cli.command,Some(Command::Project(ProjectCommand::Create{apks,..}))if apks.len()==2)
        );
        assert!(
            Invocation::try_parse_from([
                "f1",
                "annotation",
                "add",
                "--file",
                "Main.java",
                "--category",
                "not-a-kind"
            ])
            .is_err()
        );
    }
}

#[derive(Subcommand, Debug)]
pub enum DynamicCommand {
    /// Search, inspect and import public Frida CodeShare scripts
    #[command(subcommand)]
    Codeshare(DynamicCodeshare),
    /// Create/select a Dynamic tab for a manifest component (full name)
    Component { name: String },
    /// Enumerate declared Java methods and constructors through Frida
    Methods,
    /// Append a hook for all overloads of a method in the component tab
    Hook { name: String },
    /// Configure or send this component's explicit intent
    Intent {
        #[arg(long)]
        action: Option<String>,
        #[arg(long)]
        uri: Option<String>,
        #[arg(long)]
        category: Option<String>,
        #[arg(long)]
        flags: Option<String>,
        #[arg(long)]
        extras: Option<String>,
        #[arg(long)]
        send: bool,
    },
    /// Inspect the active Dynamic workspace
    Show,
    #[command(subcommand)]
    Tabs(DynamicTabs),
    #[command(subcommand)]
    Scripts(DynamicScripts),
    #[command(subcommand)]
    Builtin(DynamicBuiltin),
    #[command(subcommand)]
    Proxy(DynamicProxy),
    /// Choose attach to running app or spawn with early hooks
    Mode {
        #[arg(value_enum)]
        mode: DynamicMode,
    },
    /// Run enabled scripts until Ctrl+C or optional duration expires
    Run {
        /// Run this saved tab without changing the active tab
        #[arg(long)]
        tab_id: Option<u64>,
        #[arg(long)]
        spawn: bool,
        #[arg(long, value_parser = clap::value_parser!(u64).range(1..))]
        duration: Option<u64>,
    },
}
#[derive(Subcommand, Debug)]
pub enum DynamicCodeshare {
    Search {
        query: String,
        #[arg(long, default_value_t=50, value_parser=clap::value_parser!(u16).range(1..=100))]
        limit: u16,
    },
    /// Read JavaScript without running or saving it (author/slug)
    Show { project: String },
    /// Save a separate disabled script in the selected Dynamic tab
    Import {
        project: String,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        tab: Option<u64>,
    },
}
#[derive(Subcommand, Debug)]
pub enum DynamicTabs {
    List,
    New { name: String },
    Use { name: String },
    Close { name: String },
}
#[derive(Subcommand, Debug)]
pub enum DynamicScripts {
    List,
    /// Create an enabled custom script, optionally importing a UTF-8 JavaScript file
    Add {
        name: String,
        #[arg(long)]
        file: Option<PathBuf>,
    },
    Show {
        name: String,
    },
    Set {
        name: String,
        #[arg(long)]
        file: PathBuf,
    },
    Enable {
        name: String,
    },
    Disable {
        name: String,
    },
    Remove {
        name: String,
    },
}
#[derive(Subcommand, Debug)]
pub enum DynamicBuiltin {
    List,
    /// Save a JavaScript file to the app-wide script library
    Save {
        #[arg(long)]
        name: String,
        #[arg(long)]
        file: PathBuf,
    },
    Enable {
        #[arg(required = true)]
        ids: Vec<String>,
    },
    Disable {
        #[arg(required = true)]
        ids: Vec<String>,
    },
}
#[derive(Subcommand, Debug)]
pub enum DynamicProxy {
    /// Route Android HTTP(S) to an existing desktop proxy; loopback uses ADB reverse
    Start {
        #[arg(long)]
        host: Option<String>,
        #[arg(long)]
        port: Option<u16>,
    },
    /// Restore the device's previous proxy settings and F1-owned reverse mapping
    Stop,
    /// Show F1's persisted proxy recovery record for the selected device
    Status,
}
#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum DynamicMode {
    Attach,
    Spawn,
}

#[derive(Subcommand, Debug)]
pub enum ReportCommand {
    Component {
        name: String,
    },
    Permission {
        name: String,
    },
    Code {
        file: PathBuf,
        #[arg(long, default_value_t = 1)]
        start_line: usize,
        #[arg(long)]
        end_line: Option<usize>,
    },
    Script {
        name: String,
        #[arg(long, default_value_t = 1)]
        start_line: usize,
        #[arg(long)]
        end_line: Option<usize>,
    },
}

#[derive(Subcommand, Debug)]
pub enum AiCommand {
    /// Review the application using existing tools; save source-backed findings and coverage
    Scan {
        #[arg(long, default_value = "")]
        prompt: String,
        #[arg(long)]
        dry_run: bool,
        #[command(flatten)]
        options: AiRunOptions,
    },
    /// Manage task-specific AI skills (declarative instructions and registered tools)
    #[command(subcommand)]
    Skill(AiSkillCommand),
    /// Manifest-prioritized recursive AI naming through JADX, with resumable checkpoints
    #[command(subcommand)]
    Deobfuscate(DeobfuscateCommand),
    /// Ask AI to investigate the selected project, annotate code or prepare Dynamic scripts
    Ask {
        prompt: String,
        #[command(flatten)]
        options: AiRunOptions,
    },
    /// Analyze a decompiled file or a selected source range
    Analyze {
        file: PathBuf,
        #[arg(
            long,
            default_value = f1tool::ai::ANALYZE_PROMPT
        )]
        prompt: String,
        #[command(flatten)]
        range: RangeArgs,
        #[command(flatten)]
        options: AiRunOptions,
    },
    /// Write a saved PoC from a full file, annotation, or source range
    Poc {
        file: PathBuf,
        #[arg(long, value_parser=clap::value_parser!(u64).range(1..))]
        annotation: Option<u64>,
        /// Update a notebook by name or ID; otherwise find and continue a matching PoC
        #[arg(long)]
        notebook: Option<String>,
        #[arg(long, default_value = "")]
        prompt: String,
        /// Show the prepared task without contacting AI or modifying notebooks
        #[arg(long)]
        dry_run: bool,
        #[command(flatten)]
        range: RangeArgs,
        #[command(flatten)]
        options: AiRunOptions,
    },
    /// Run an existing PoC through AI, in order, inspecting real outputs
    RunPoc {
        /// Exact notebook name or ID; otherwise AI asks you to choose
        notebook: Option<String>,
        #[arg(long, default_value = "")]
        prompt: String,
        /// Show task preparation without calling AI or executing cells
        #[arg(long)]
        dry_run: bool,
        #[command(flatten)]
        options: AiRunOptions,
    },
    /// Start an interactive, project-bound AI conversation
    Chat {
        #[command(flatten)]
        options: AiRunOptions,
    },
    /// Show configuration and default profile (never prints API keys)
    Status,
    #[command(subcommand)]
    Profile(AiProfileCommand),
    #[command(subcommand)]
    Credential(AiCredentialCommand),
}
#[derive(Subcommand, Debug)]
pub enum AiSkillCommand {
    List,
    Show {
        id: String,
    },
    /// Install a local F1 skill JSON manifest; never executes bundled code
    Install {
        file: PathBuf,
        #[arg(long)]
        replace: bool,
    },
    Enable {
        id: String,
    },
    Disable {
        id: String,
    },
    /// Remove an installed custom skill (bundled skills can only be disabled)
    Remove {
        id: String,
    },
}
#[derive(Subcommand, Debug)]
pub enum DeobfuscateCommand {
    /// Run the managed background workflow; Ctrl+C stops and retains completed aliases
    Run(DeobfuscateOptions),
    /// Show the ordered class/dependency plan without calling AI or changing aliases
    Plan(DeobfuscateOptions),
    Status,
    Stop,
}
#[derive(Args, Debug)]
pub struct DeobfuscateOptions {
    /// Repeat for an original class name, sources/...java, or CLASS#METHOD(signature)
    #[arg(long = "priority")]
    priorities: Vec<String>,
    #[arg(long, default_value_t = 3)]
    depth: usize,
    #[arg(long, default_value_t = 30)]
    max_classes: usize,
    #[arg(long, default_value_t = 60)]
    max_renames: usize,
    #[arg(long, default_value_t = 3)]
    rounds: usize,
    #[arg(long, default_value_t = 0.85)]
    confidence: f64,
    #[arg(long)]
    include_libraries: bool,
    /// Record suggestions without applying them
    #[arg(long)]
    dry_run: bool,
    #[arg(long)]
    profile: Option<String>,
    /// Reuse the saved queue and bounds, retrying interrupted/failed/limited classes
    #[arg(long)]
    resume: bool,
}
impl DeobfuscateOptions {
    fn options(&self) -> f1tool::deobfuscation::Options {
        f1tool::deobfuscation::Options {
            priorities: self.priorities.clone(),
            max_depth: self.depth,
            max_classes: self.max_classes,
            max_renames: self.max_renames,
            max_rounds: self.rounds,
            confidence: self.confidence,
            include_libraries: self.include_libraries,
            dry_run: self.dry_run,
            profile: self.profile.clone(),
            resume: self.resume,
        }
    }
}
#[derive(Subcommand, Debug)]
pub enum AiProfileCommand {
    List,
    Show {
        name: String,
    },
    Add {
        name: String,
        #[arg(long, default_value = "openai")]
        provider: f1tool::ai::Provider,
        #[arg(long)]
        model: String,
        #[command(flatten)]
        options: AiProfileOptions,
    },
    Set {
        name: String,
        #[arg(long = "name")]
        new_name: Option<String>,
        #[arg(long)]
        provider: Option<f1tool::ai::Provider>,
        #[arg(long)]
        model: Option<String>,
        #[command(flatten)]
        options: AiProfileOptions,
    },
    Use {
        name: String,
    },
    /// Remove a profile and its key when it uses Keychain authentication
    Remove {
        name: String,
    },
}
#[derive(Args, Debug, Default)]
pub struct AiProfileOptions {
    /// model-api (F1 agent) or opencode (external ACP agent)
    #[arg(long)]
    pub backend: Option<f1tool::ai::BackendKind>,
    /// OpenCode executable name on PATH or absolute path (never a shell command)
    #[arg(long)]
    pub executable: Option<String>,
    #[arg(long)]
    pub endpoint: Option<String>,
    #[arg(long, value_parser = ["none", "environment", "keychain"])]
    pub auth: Option<String>,
    #[arg(long)]
    pub env_var: Option<String>,
    #[arg(long)]
    pub context_tokens: Option<u32>,
    #[arg(long)]
    pub output_tokens: Option<u32>,
    #[arg(long)]
    pub max_tool_calls: Option<u32>,
    #[arg(long)]
    pub timeout_seconds: Option<u32>,
    #[arg(long)]
    pub access: Option<f1tool::ai::Access>,
    /// Ask before each AI execution, or explicitly auto-approve enabled actions
    #[arg(long)]
    pub execution_mode: Option<f1tool::ai::ExecutionMode>,
    #[arg(long, action = clap::ArgAction::Set)]
    pub save_history: Option<bool>,
}
#[derive(Subcommand, Debug)]
pub enum AiCredentialCommand {
    /// Store a key using a hidden prompt, or read one line with --stdin
    Set {
        name: String,
        #[arg(long)]
        stdin: bool,
    },
    /// Delete this profile's key from the OS credential store
    Clear { name: String },
    /// Check availability without exposing the credential or contacting the provider
    Status { name: String },
}

#[derive(Args, Debug, Default)]
pub struct AiRunOptions {
    /// Override this task's execution approvals (ask or auto)
    #[arg(long)]
    pub execution_mode: Option<f1tool::ai::ExecutionMode>,
    /// Saved AI profile name (otherwise uses the default)
    #[arg(long)]
    pub profile: Option<String>,
    /// Add an enabled installed skill to this task (repeatable)
    #[arg(long = "skill")]
    pub skills: Vec<String>,
    /// Analyze only supplied context, for models without function calling
    #[arg(long)]
    pub no_tools: bool,
}

#[derive(Subcommand, Debug)]
pub enum PocCommand {
    List,
    Create {
        name: String,
    },
    Show {
        notebook: Option<String>,
    },
    Use {
        notebook: String,
    },
    Rename {
        #[arg(long)]
        notebook: Option<String>,
        name: String,
    },
    Package {
        #[arg(long)]
        notebook: Option<String>,
        #[arg(long = "target-package", conflicts_with = "clear")]
        target_package: Option<String>,
        #[arg(long)]
        clear: bool,
    },
    Remove {
        notebook: String,
        #[arg(long)]
        yes: bool,
    },
    #[command(subcommand)]
    Cell(PocCell),
    Run {
        #[arg(long)]
        notebook: Option<String>,
        #[arg(long, conflicts_with = "all")]
        cell: Option<u64>,
        #[arg(long)]
        all: bool,
    },
    Output {
        notebook: Option<String>,
    },
    Export {
        notebook: Option<String>,
    },
}
#[derive(Subcommand, Debug)]
pub enum PocCell {
    Add {
        #[arg(long)]
        notebook: Option<String>,
        #[arg(long="type",value_parser=["markdown","snippet","python","frida","adb","bash","http"])]
        kind: String,
        #[arg(long)]
        title: String,
        #[arg(long, conflicts_with = "file")]
        source: Option<String>,
        #[arg(long)]
        file: Option<PathBuf>,
        #[arg(long)]
        language: Option<String>,
        #[arg(long, default_value_t = 60)]
        timeout: u32,
        #[arg(long)]
        spawn: bool,
        #[arg(long, default_value_t = 0)]
        wait: u32,
        #[arg(long)]
        after: Option<u64>,
    },
    Set {
        id: u64,
        #[arg(long)]
        notebook: Option<String>,
        #[arg(long="type",value_parser=["markdown","snippet","python","frida","adb","bash","http"])]
        kind: String,
        #[arg(long)]
        title: String,
        #[arg(long, conflicts_with = "file")]
        source: Option<String>,
        #[arg(long)]
        file: Option<PathBuf>,
        #[arg(long)]
        language: Option<String>,
        #[arg(long, default_value_t = 60)]
        timeout: u32,
        #[arg(long)]
        spawn: bool,
        #[arg(long, default_value_t = 0)]
        wait: u32,
    },
    Remove {
        id: u64,
        #[arg(long)]
        notebook: Option<String>,
        #[arg(long)]
        yes: bool,
    },
    Move {
        id: u64,
        position: usize,
        #[arg(long)]
        notebook: Option<String>,
    },
    Source {
        file: PathBuf,
        #[arg(long, default_value_t = 1)]
        line: usize,
        #[arg(long)]
        end_line: Option<usize>,
        #[arg(long)]
        notebook: Option<String>,
    },
    Manifest {
        name: String,
        #[arg(long)]
        permission: bool,
        #[arg(long)]
        notebook: Option<String>,
    },
    Script {
        name: String,
        #[arg(long, default_value_t = 0)]
        tab: u64,
        #[arg(long)]
        notebook: Option<String>,
    },
}

#[derive(Subcommand, Debug)]
pub enum ApiCommand {
    /// Parse decompiled Java/Kotlin source; refresh code findings and preserve manual/AI entries
    Scan,
    /// List saved findings and separate Retrofit configuration candidates
    List,
    /// Show one endpoint and its saved source evidence
    Show { id: String },
    /// Edit a saved endpoint, preserving its identity and declaration
    Edit {
        id: String,
        #[arg(long)]
        method: Option<String>,
        #[arg(long)]
        path: Option<String>,
        /// Empty string clears the confirmed base URL
        #[arg(long)]
        base_url: Option<String>,
        #[arg(long)]
        notes: Option<String>,
    },
    /// Export confirmed endpoints as offline HAR templates for Burp
    Export,
    /// Review and correct the inventory with the configured AI profile and scoped source tools
    Review {
        #[command(flatten)]
        options: AiRunOptions,
    },
    /// Listen to HTTP requests from the selected Android app until Ctrl+C
    Capture {
        #[arg(long)]
        spawn: bool,
        #[arg(long, value_parser=clap::value_parser!(u64).range(1..))]
        duration: Option<u64>,
    },
    /// Merge actual proxy observations from a HAR file into this APK
    ImportHar { file: PathBuf },
    /// Explicitly send a raw HTTP request from a file (HTTP replay transport required)
    Send {
        #[arg(long)]
        target: String,
        #[arg(long)]
        file: PathBuf,
    },
    /// Export an offline request template; use --copy to copy it without sending it
    Request {
        id: String,
        #[arg(long, default_value = "curl", value_parser = ["curl", "burp"])]
        format: String,
    },
    /// Add a manual endpoint without contacting it
    Add {
        #[arg(long, default_value = "GET")]
        method: String,
        #[arg(long)]
        path: String,
        #[arg(long)]
        base_url: Option<String>,
        #[arg(long, default_value = "")]
        notes: String,
    },
    /// Remove a saved finding; code removals persist until the source changes
    Remove { id: String },
}
