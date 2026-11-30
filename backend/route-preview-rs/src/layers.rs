pub fn copper_layers(layer_count: usize) -> Vec<String> {
    let n = layer_count.clamp(2, 20);
    let mut names = vec!["front_copper".to_string()];
    for i in 1..n - 1 {
        names.push(format!("in{}_copper", i));
    }
    names.push("back_copper".to_string());
    names
}
pub fn layer_index(name: &str, layer_count: usize) -> usize {
    if name == "front_copper" {
        return 0;
    }
    if name == "back_copper" {
        return layer_count.saturating_sub(1);
    }
    if let Some(rest) = name.strip_prefix("in") {
        if let Some(num) = rest.strip_suffix("_copper") {
            if let Ok(k) = num.parse::<usize>() {
                if k >= 1 && k < layer_count.saturating_sub(1) {
                    return k;
                }
            }
        }
    }
    0
}
