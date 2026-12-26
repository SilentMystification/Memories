//! What is particular about videos.

/// Milliseconds as people write lengths: `0:07`, `12:30` or `1:02:03`.
pub(crate) fn length(milliseconds: u32) -> String {
    let seconds = milliseconds / 1000;
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    match hours {
        0 => format!("{minutes}:{seconds:02}"),
        _ => format!("{hours}:{minutes:02}:{seconds:02}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lengths_are_easy_to_read() {
        let texts = [0, 7_999, 750_000, 3_723_000, u32::MAX].map(length);
        assert_eq!(texts, ["0:00", "0:07", "12:30", "1:02:03", "1193:02:47"]);
    }
}
