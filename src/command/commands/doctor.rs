use super::*;
pub(crate) fn doctor(cli: &Invocation) -> Result<()> {
    output::value(cli, &f1tool::api::doctor())
}
