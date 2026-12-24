use icu_normalizer::DecomposingNormalizerBorrowed;

/// Lower case without accents, so `tim lai` finds `tìm lại`.
pub fn fold(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        fold_char(c, &mut out);
    }
    out
}

pub fn fold_char(c: char, out: &mut String) {
    if c.is_ascii() {
        out.push(c.to_ascii_lowercase());
        return;
    }
    for part in DecomposingNormalizerBorrowed::new_nfd().normalize_iter(c.to_lowercase()) {
        match part {
            '\u{300}'..='\u{36f}' => {}
            'đ' => out.push('d'),
            other => out.push(other),
        }
    }
}
