/// Such as "1 photo" and "5 photos", for a noun that takes an "s".
pub(crate) fn counted(count: impl std::fmt::Display, noun: &str) -> String {
    let count = count.to_string();
    let plural = if count == "1" { "" } else { "s" };
    format!("{count} {noun}{plural}")
}

#[cfg(test)]
mod tests {
    #[test]
    fn one_is_without_an_s() {
        assert_eq!(super::counted(1, "photo"), "1 photo");
        assert_eq!(super::counted(0u32, "photo"), "0 photos");
        assert_eq!(super::counted(21usize, "face"), "21 faces");
    }
}
