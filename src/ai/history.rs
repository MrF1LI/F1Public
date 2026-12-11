use super::*;
use std::{fs, io::Write, path::PathBuf};
pub(crate) fn save(
    request: &super::Request,
    profile: &Profile,
    conversation: &Conversation,
    diagnostics: &super::TaskDiagnostics,
    failure: Option<&str>,
) -> Result<PathBuf> {
    let mut path = fs::canonicalize(&request.project.path)?;
    for part in ["AI", "Conversations"] {
        path.push(part);
        match fs::create_dir(&path) {
            Ok(()) => (),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
            Err(e) => return Err(e.into()),
        };
        ensure!(
            fs::symlink_metadata(&path)?.file_type().is_dir(),
            "Conversation history directory must be a real directory"
        );
    }
    let data = serde_json::to_vec_pretty(
        &serde_json::json!({"version":2,"pending_request":failure.map(|_|serde_json::json!({"task":request.task,"package":request.package,"prompt":request.prompt,"selection":request.selection})),"diagnostics":diagnostics,"failure":failure,"profile":profile.name,"backend":profile.backend,"provider":profile.provider,"model":profile.model,"execution_mode":profile.execution,"conversation":conversation}),
    )?;
    ensure!(
        data.len() <= 2 * 1024 * 1024,
        "Conversation history exceeds 2 MiB"
    );
    let mut file = tempfile::NamedTempFile::new_in(&path)?;
    file.write_all(&data)?;
    file.as_file().sync_all()?;
    let name = format!(
        "{}-{}.json",
        chrono::Utc::now().format("%Y%m%dT%H%M%S%.9f"),
        std::process::id()
    );
    let result = path.join(name);
    file.persist_noclobber(&result).map_err(|e| e.error)?;
    Ok(result)
}
