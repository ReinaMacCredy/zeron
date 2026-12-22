//! The line under a message a visual sent, around its title: the desktop's
//! (apps/zgx/ui/screens/chat/row_props.luau, apps/zgx/src/chat.rs `split_visual_label`).

const BEFORE: &str = "(Sent from \"";
const AFTER: &str = "\", not typed.)";

pub(crate) fn labelled(text: &str, title: &str) -> String {
    let title = title
        .split(['\r', '\n'])
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    format!("{text}\n\n{BEFORE}{title}{AFTER}")
}

pub(crate) fn split(text: &str) -> (&str, Option<&str>) {
    let Some((body, last)) = text.trim_end().rsplit_once('\n') else {
        return (text, None);
    };
    match last
        .trim()
        .strip_prefix(BEFORE)
        .and_then(|rest| rest.strip_suffix(AFTER))
    {
        Some(title) => (body.trim_end(), Some(title)),
        None => (text, None),
    }
}
