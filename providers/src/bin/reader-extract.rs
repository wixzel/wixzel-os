//! Provider for `reader.extract`; see `wx_provider::reader`.

fn main() -> std::process::ExitCode {
    wx_provider::serve(wx_provider::reader::handle)
}
