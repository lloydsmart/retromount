pub(crate) fn parse_disc_info_from_name(name: &str) -> (String, u32) {
    let lower = name.to_lowercase();

    let patterns = ["disc", "cd", "disk", "vol"];

    for pattern in patterns {
        if let Some(idx) = lower.rfind(pattern) {
            let after = &lower[idx + pattern.len()..];

            let number: String = after
                .chars()
                .skip_while(|c| !c.is_ascii_digit())
                .take_while(|c| c.is_ascii_digit())
                .collect();

            if let Ok(num) = number.parse::<u32>() {
                let Some(prefix) = name.get(..idx) else {
                    continue;
                };
                let base = prefix
                    .trim_end_matches(|c: char| {
                        c == '_' || c == '-' || c == ' ' || c == '(' || c == '['
                    })
                    .trim()
                    .to_string();

                return (base, num);
            }
        }
    }

    (name.to_string(), 1)
}
