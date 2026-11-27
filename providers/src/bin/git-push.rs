//! Provider for `git.push`; see `wx_provider::git_push`.

fn main() -> std::process::ExitCode {
    wx_provider::serve(wx_provider::git_push::handle)
}
