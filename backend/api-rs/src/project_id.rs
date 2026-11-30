pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 200
        && id.trim() == id
        && !id.chars().any(char::is_control)
        && !id.contains(['/', '\\', '%', '?', '#'])
        && id != "."
        && id != ".."
        && id != "import"
}
