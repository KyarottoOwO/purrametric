/// No manifest: Microsoft asks for none in a DLL for the audio engine.
fn main() {
    program_info::embed("apo.rc", &[]);
}
