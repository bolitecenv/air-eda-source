mod fingerprint;

fn main() {
    fingerprint::emit(std::path::Path::new("."));
}
