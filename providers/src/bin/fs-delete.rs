//! Provider for `fs.delete`: deletes one file in a location, or in one folder
//! inside it. `capd` keeps a copy first (docs/milestones/m2-guardrails.md).

fn main() -> std::process::ExitCode {
    wx_provider::serve(wx_provider::fs_destroy::delete)
}
