//! Provider for `fs.replace_text_file`: overwrites one existing text file.
//! `capd` keeps a copy of the old one first (docs/milestones/m2-guardrails.md).

fn main() -> std::process::ExitCode {
    wx_provider::serve(wx_provider::fs_destroy::replace)
}
