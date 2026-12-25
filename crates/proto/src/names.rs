//! Names somebody else chose (a page, an app, a plugin, a pull request), as the person reads them.

/// Characters that render as nothing but still reach the model, or turn the
/// text around them: bidi overrides, zero-width and joiner characters, tag
/// characters, variation selectors and fillers. These names are untrusted, and
/// the person must see what they say yes to and everything the agent will read.
pub fn invisible(c: char) -> bool {
    matches!(
        c as u32,
        0x00AD
            | 0x034F
            | 0x061C
            | 0x115F..=0x1160
            | 0x17B4..=0x17B5
            | 0x180B..=0x180F
            | 0x200B..=0x200F
            | 0x202A..=0x202E
            | 0x2060..=0x206F
            | 0x3164
            | 0xFE00..=0xFE0F
            | 0xFEFF
            | 0xFFA0
            | 0xFFF9..=0xFFFB
            | 0x1D173..=0x1D17A
            | 0xE0000..=0xE007F
            | 0xE0100..=0xE01EF
    )
}

/// `text` on one line, `most` characters at the longest, with nothing in it the person cannot see.
pub fn plain(text: &str, most: usize) -> String {
    let line = one_line(text);
    if line.chars().count() <= most {
        return line;
    }
    line.chars().take(most - 1).chain(['…']).collect()
}

const FILE_END: usize = 16;

/// A file's name, cut in its middle: the end says what the file is.
pub fn plain_file(name: &str, most: usize) -> String {
    let line = one_line(name);
    let length = line.chars().count();
    if length <= most {
        return line;
    }
    let start = line.chars().take(most - FILE_END - 1);
    let end = line.chars().skip(length - FILE_END);
    start.chain(['…']).chain(end).collect()
}

fn one_line(text: &str) -> String {
    let seen: String = text
        .chars()
        // The blank braille cell draws as a space and is not one.
        .map(|c| {
            if c.is_whitespace() || c == '\u{2800}' {
                ' '
            } else {
                c
            }
        })
        .filter(|c| !c.is_control() && !invisible(*c))
        .collect();
    seen.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_shows_all_it_is_and_a_file_always_its_end() {
        assert_eq!(plain("Saf\u{200B}ari\u{2066}\n\tBeta", 60), "Safari Beta");
        assert_eq!(plain(&"é".repeat(61), 60), format!("{}…", "é".repeat(59)));
        assert_eq!(plain(&"é".repeat(60), 60), "é".repeat(60));
        for (name, shown) in [
            ("invoice\u{202E}fdp.exe", "invoicefdp.exe".to_owned()),
            ("mẫu đơn.pdf", "mẫu đơn.pdf".to_owned()),
            (
                &format!("a.pdf{}.exe", " ".repeat(100)),
                "a.pdf .exe".to_owned(),
            ),
            (
                &format!("a.pdf{}.exe", "\u{2800}".repeat(100)),
                "a.pdf .exe".to_owned(),
            ),
            (
                &format!("invoice.pdf{}.exe", "ế".repeat(200)),
                format!("invoice.pdf{}…{}.exe", "ế".repeat(52), "ế".repeat(12)),
            ),
        ] {
            assert_eq!(plain_file(name, 80), shown);
        }
        assert_eq!(plain_file(&"n".repeat(200), 80).chars().count(), 80);
    }
}
