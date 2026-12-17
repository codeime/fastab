//! What accepting a row types: the text, how it is quoted for the shell, and
//! what it deletes. Nothing here touches the controller.

use fastab_engine::ranking_root_command;
use fastab_overlay::{SuggestionItem, unquote_shell_token};
use unicode_width::UnicodeWidthChar;

/// The legacy overlay did not offer completions while the caret was in the
/// middle of a token. It only completed the text to the left when the next
/// character was whitespace (or the caret was at the end of the buffer).
pub(super) fn cursor_is_inside_word(buffer: &str, cursor: u32) -> bool {
    let Ok(mut cursor) = usize::try_from(cursor) else {
        return false;
    };
    cursor = cursor.min(buffer.len());
    while cursor < buffer.len() && !buffer.is_char_boundary(cursor) {
        cursor += 1;
    }
    buffer[cursor..].chars().next().is_some_and(|ch| !ch.is_whitespace())
}

pub(super) fn insertion_changes_buffer(insertion: &str, deletion: i64, execute: bool) -> bool {
    deletion != 0 || !insertion.is_empty() || execute
}

pub(super) fn immediate_for_insert(execute: bool, insertion: &str) -> bool {
    // `{cursor}` is resolved by appending `\x1b[D` after the rest of the
    // insertion, which can leave a newline that is no longer at the end.
    // Figterm would then send an extra `\r` on top of that `\n`.
    execute && !insertion.contains('\n')
}

/// Predict the edit-buffer notification produced by a regular insertion.
///
/// `cursor` is a byte offset into the shell buffer, while `deletion` counts
/// shell characters (the same units used by the backspaces sent to figterm).
/// The only control sequences emitted in an insertion are cursor arrows; they
/// move the cursor without becoming buffer text.
#[cfg(test)]
pub(super) fn predicted_buffer_after_insert(
    buffer: &str,
    cursor: u32,
    insertion: &str,
    deletion: i64,
) -> Option<(String, u32)> {
    predicted_buffer_after_insert_with_offset(buffer, cursor, insertion, deletion, 0)
}

pub(super) fn predicted_buffer_after_insert_with_offset(
    buffer: &str,
    cursor: u32,
    insertion: &str,
    deletion: i64,
    offset: i64,
) -> Option<(String, u32)> {
    let cursor = usize::try_from(cursor).ok()?;
    if cursor > buffer.len() || !buffer.is_char_boundary(cursor) {
        return None;
    }
    let insertion_cursor = move_edit_cursor(buffer, cursor, offset);
    let deletion = usize::try_from(deletion).ok()?;
    let deletion_start = previous_edit_boundary(buffer, insertion_cursor, deletion);
    let mut result =
        String::with_capacity(buffer.len().saturating_sub(insertion_cursor - deletion_start) + insertion.len());
    result.push_str(&buffer[..deletion_start]);
    let mut predicted_cursor = result.len();
    // Keep the untouched tail in the simulated buffer while consuming the
    // insertion stream. This matters for a closed quote: the right-arrow
    // crossing from the newly completed value must be able to cross the
    // original closing quote before an automatic space/newline is appended.
    result.push_str(&buffer[insertion_cursor..]);

    let mut offset = 0;
    while offset < insertion.len() {
        let remaining = insertion.get(offset..)?;
        if remaining.starts_with("\x1b[D") {
            predicted_cursor = previous_edit_boundary(&result, predicted_cursor, 1);
            offset += "\x1b[D".len();
            continue;
        }
        if remaining.starts_with("\x1b[C") {
            predicted_cursor = next_edit_boundary(&result, predicted_cursor, 1);
            offset += "\x1b[C".len();
            continue;
        }
        let character = remaining.chars().next()?;
        result.insert(predicted_cursor, character);
        predicted_cursor += character.len_utf8();
        offset += character.len_utf8();
    }
    Some((result, u32::try_from(predicted_cursor).ok()?))
}

pub(super) fn move_edit_cursor(buffer: &str, cursor: usize, offset: i64) -> usize {
    if offset < 0 {
        previous_edit_boundary(buffer, cursor, offset.unsigned_abs() as usize)
    } else {
        next_edit_boundary(buffer, cursor, offset as usize)
    }
}

/// A zero-width mark (combining accent, ZWJ, variation selector) rides on the
/// character before it. Readline, fish and zsh with `COMBINING_CHARS` (macOS's
/// `/etc/zshrc` sets it) move and delete over the whole cluster, so one `\x08`
/// or `\x1b[D` covers a character plus the marks that follow it. The WebView
/// counted JS `.length` (UTF-16 code units) instead, which made an emoji cost
/// two backspaces and ate the character before it.
pub(super) fn is_attached_mark(ch: char) -> bool {
    !ch.is_control() && ch.width() == Some(0)
}

/// How many shell cursor positions `text` spans.
pub(super) fn edit_units(text: &str) -> usize {
    text.chars().filter(|&ch| !is_attached_mark(ch)).count()
}

pub(super) fn previous_edit_boundary(text: &str, from: usize, units: usize) -> usize {
    let prefix = text.get(..from).unwrap_or(text);
    let mut remaining = units;
    let mut boundary = from.min(prefix.len());
    for (index, ch) in prefix.char_indices().rev() {
        if remaining == 0 {
            break;
        }
        boundary = index;
        // Walking backwards meets a cluster's marks before its character.
        if !is_attached_mark(ch) {
            remaining -= 1;
        }
    }
    if remaining > 0 { 0 } else { boundary }
}

pub(super) fn next_edit_boundary(text: &str, from: usize, units: usize) -> usize {
    let suffix = text.get(from..).unwrap_or("");
    let mut remaining = units;
    let mut boundary = from.min(text.len());
    for (index, ch) in suffix.char_indices() {
        if !is_attached_mark(ch) {
            if remaining == 0 {
                break;
            }
            remaining -= 1;
        }
        boundary = from + index + ch.len_utf8();
    }
    boundary
}

pub(super) fn opens_new_arg(add_space: bool, should_add_space: bool, separator: Option<&str>) -> bool {
    (add_space && should_add_space) || separator.is_some()
}

pub(super) fn should_suppress_after_insert(execute: bool, kind: &str, opens_new_arg: bool, text: &str) -> bool {
    !execute && !matches!(kind, "auto-execute" | "special") && !opens_new_arg && !text.ends_with([' ', '\n', '/'])
}

pub(super) fn insertion_for(name: &str, search_term: &str) -> (String, i64) {
    if let Some(suffix) = name.strip_prefix(search_term) {
        (suffix.to_string(), 0)
    } else {
        (
            name.to_string(),
            edit_units(&deletion_term_for_search(search_term)) as i64,
        )
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ShellQuoteKind {
    Single,
    Double,
    AnsiC,
}

pub(super) fn closed_shell_quote_inner(raw_search: &str) -> Option<(ShellQuoteKind, &str)> {
    let (kind, rest) = if let Some(rest) = raw_search.strip_prefix("$'") {
        (ShellQuoteKind::AnsiC, rest)
    } else if let Some(rest) = raw_search.strip_prefix('\'') {
        (ShellQuoteKind::Single, rest)
    } else {
        (ShellQuoteKind::Double, raw_search.strip_prefix('"')?)
    };
    let closer = match kind {
        ShellQuoteKind::Single | ShellQuoteKind::AnsiC => '\'',
        ShellQuoteKind::Double => '"',
    };
    let inner = rest.strip_suffix(closer)?;
    let mut escaped = false;
    for ch in inner.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        if kind != ShellQuoteKind::Single && ch == '\\' {
            escaped = true;
            continue;
        }
        if ch == closer {
            // An unescaped closer before the final character means this is a
            // quoted fragment followed by more text, not a token whose caret
            // is immediately after its closing quote.
            return None;
        }
    }
    if escaped { None } else { Some((kind, inner)) }
}

pub(super) fn escape_insertion_inside_quote(value: &str, kind: ShellQuoteKind) -> String {
    let mut escaped = String::with_capacity(value.len());
    for ch in value.chars() {
        match kind {
            ShellQuoteKind::Single if ch == '\'' => escaped.push_str("'\"'\"'"),
            ShellQuoteKind::Double if matches!(ch, '$' | '`' | '"' | '\\' | '\n') => {
                escaped.push('\\');
                escaped.push(ch);
            },
            ShellQuoteKind::AnsiC if matches!(ch, '\\' | '\'') => {
                escaped.push('\\');
                escaped.push(ch);
            },
            _ => escaped.push(ch),
        }
    }
    escaped
}

pub(super) fn split_closed_quote_suffix(text: &str, trailing_space: bool, trailing_newline: bool) -> (&str, &str) {
    let mut inside_end = text.len();
    if trailing_newline {
        inside_end = text
            .get(..inside_end)
            .and_then(|text| text.strip_suffix('\n'))
            .map_or(inside_end, str::len);
    }
    if trailing_space {
        inside_end = text
            .get(..inside_end)
            .and_then(|text| text.strip_suffix(' '))
            .map_or(inside_end, str::len);
    }
    (&text[..inside_end], &text[inside_end..])
}

/// Move only the completion's token text inside a closed quote. Automatic
/// spaces and execute newlines belong after that quote, so the insertion
/// stream crosses it with one right-arrow before appending those suffixes.
pub(super) fn insertion_edit_for_raw_search(
    raw_search: &str,
    insertion: String,
    deletion: i64,
    quote_aware: bool,
    trailing_space: bool,
    trailing_newline: bool,
) -> (String, i64, Option<i64>) {
    let Some((quote_kind, _)) = closed_shell_quote_inner(raw_search) else {
        return (insertion, deletion, None);
    };
    // An explicit `insertValue` is already shell text, not necessarily the
    // plain value represented by this query. It may intentionally contain
    // quotes, separators, or a cursor marker, so moving its edit point inside
    // the existing quote can change the command's meaning. Keep the legacy
    // replacement protocol for that case; only plain-name/file insertions
    // have enough information for quote-native editing.
    if !quote_aware {
        return (insertion, deletion, None);
    }
    // A cursor marker is an explicit request to leave the caret at a position
    // inside the inserted text. Do not move that caret back across the quote;
    // the marker path has its own cursor semantics.
    if insertion.contains("\x1b[D") {
        return (insertion, deletion, None);
    }
    // `insertion_for` normally receives the unquoted value. For a replacement
    // inside a closed quote, however, backspaces must count the raw shell
    // characters (including escapes), not the decoded value, or they can eat
    // the opening quote as well.
    let deletion = if deletion > 0 {
        closed_shell_quote_inner(raw_search).map_or(deletion, |(_, inner)| edit_units(inner) as i64)
    } else {
        deletion
    };
    let offset = -1;
    // Keep automatic suffixes outside the quote before re-encoding the value:
    // a double-quoted newline is escaped, while an execute newline must stay
    // a literal line break after the closing quote.
    let (raw_inside, outside) = split_closed_quote_suffix(&insertion, trailing_space, trailing_newline);
    let inside = if quote_aware {
        let value = unquote_shell_token(raw_inside);
        escape_insertion_inside_quote(&value, quote_kind)
    } else {
        raw_inside.to_string()
    };
    if inside.is_empty() {
        // An exact quoted acceptance may only have an automatic suffix. It is
        // already at the correct position, after the closing quote.
        return (insertion, deletion, None);
    }
    let mut stream = String::with_capacity(insertion.len() + "\x1b[C".len());
    stream.push_str(&inside);
    stream.push_str("\x1b[C");
    stream.push_str(outside);
    (stream, deletion, Some(offset))
}

pub(super) fn insertion_edit_for_kind(
    raw_search: &str,
    insertion: String,
    deletion: i64,
    kind: &str,
    quote_aware: bool,
    trailing_space: bool,
    trailing_newline: bool,
) -> (String, i64, Option<i64>) {
    if matches!(kind, "auto-execute" | "special") {
        // Actions operate on the current buffer rather than replacing the
        // typed token. They must remain at the caret even if that token
        // happens to end in a quote.
        (insertion, deletion, None)
    } else {
        insertion_edit_for_raw_search(
            raw_search,
            insertion,
            deletion,
            quote_aware,
            trailing_space,
            trailing_newline,
        )
    }
}

/// Count deletion in the same units as the typed token.
///
/// WebView reconstructed an escaped space from innerText (`my file` → `my\ file`).
/// Native `search_term` is already the raw token, so injecting `\ ` into a
/// still-quoted query (`'my file`) adds a backslash the user never typed.
/// A typed `\ ` is already two characters and must stay that way.
pub(super) fn deletion_term_for_search(search_term: &str) -> String {
    if search_term.contains('\'') || search_term.contains('"') || search_term.contains(r"\ ") {
        search_term.to_string()
    } else {
        search_term.replacen(' ', r"\ ", 1)
    }
}

pub(super) fn insertion_for_kind(name: &str, search_term: &str, kind: &str) -> (String, i64) {
    if matches!(kind, "auto-execute" | "special") {
        (name.to_string(), 0)
    } else {
        insertion_for(name, search_term)
    }
}

pub(super) fn insertion_search_term(
    kind: &str,
    raw_search: &str,
    query_term: Option<&str>,
    insert_text: &str,
) -> String {
    // Shortcut matching strips the leading `?`, but the accepted edit must
    // replace that prefix too. The WebView added one deletion explicitly;
    // using the raw token here is the same operation and also handles Unicode
    // by letting `insertion_for` count shell characters.
    if kind == "shortcut" {
        raw_search.to_string()
    } else {
        // Same candidate order as Tab Partial: a stamped getQueryTerm tail
        // that does not prefix the row (`fo` vs `src/foo/` from `'src/fo`)
        // must not win, or Full/Enter/click delete two characters and
        // insert the whole name (`'src/src/foo/`).
        prefix_insertion_search(insert_text, raw_search, query_term)
    }
}

/// Search used to compute a Tab Partial suffix against the (possibly escaped) shared prefix.
pub(super) fn prefix_insertion_search(shared: &str, raw_search: &str, query_term: Option<&str>) -> String {
    let unquoted_query = query_term.map(unquote_shell_token);
    let unquoted_raw = unquote_shell_token(raw_search);
    let candidates = [
        unquoted_query.clone(),
        Some(unquoted_raw.clone()),
        query_term.map(str::to_string),
        Some(raw_search.to_string()),
    ];
    for candidate in candidates.into_iter().flatten() {
        if candidate.is_empty() {
            continue;
        }
        if shared.starts_with(&candidate) || shared.to_ascii_lowercase().starts_with(&candidate.to_ascii_lowercase()) {
            return candidate;
        }
    }
    unquoted_raw
}

/// WebView `rootCommand === "?"` adds two deletions for `?` + space.
/// Glued `?la` already deletes the `?` via the raw token and must not get extra.
pub(super) fn apply_shortcut_palette_deletion(
    buffer: &str,
    search_term: &str,
    insertion: String,
    deletion: i64,
    full_text: &str,
) -> (String, i64) {
    if search_term.starts_with('?') {
        return (insertion, deletion);
    }
    // WebView `rootCommand === "?"` is the current command, not the first
    // token of the whole buffer (`echo x && ? deploy`).
    if ranking_root_command(buffer, None) != "?" {
        return (insertion, deletion);
    }
    let query = edit_units(search_term) as i64;
    (full_text.to_string(), query + 2)
}

#[cfg(test)]
pub(super) fn full_insertion(name: &str, kind: &str, args_hint: &str, add_space: bool) -> String {
    let is_folder = matches!(kind, "folder" | "dir");
    let mut text = escape_insertion(name, is_folder);
    if add_space && should_add_space(kind, args_hint) && !text.ends_with([' ', '\n', '/']) {
        text.push(' ');
    }
    text
}

/// Escape spaces in a Tab common prefix the way a shell path needs them.
/// History rows like `checkout main` / `checkout master` share `checkout `;
/// treating that token-boundary space as `\\ ` yields `git checkout\`.
pub(super) fn escape_tab_prefix(shared: &str, kind: &str) -> String {
    if matches!(kind, "file" | "folder" | "dir") {
        shared.replace(' ', r"\ ")
    } else {
        shared.to_string()
    }
}

/// Does the common prefix already spell out the row's own insertion?
/// Fig compared the two before deciding whether Tab was a partial completion
/// or a full acceptance, using the bare insertion — without the trailing space
/// or newline an acceptance would append.
pub(super) fn prefix_completes_row(shared: &str, item: &SuggestionItem) -> bool {
    if item.kind == "auto-execute" {
        return false;
    }
    escape_tab_prefix(shared, &item.kind)
        == full_insertion_for_item(
            &item.name,
            item.insert_value.as_deref(),
            &item.kind,
            item.separator_to_add.as_deref(),
            false,
            false,
            false,
        )
}

/// Build the accepted text using the metadata carried by a Fig suggestion.
/// `insert_value` wins over the display name for all non-file suggestions;
/// file/folder suggestions retain the shell escaping path from the old UI.
pub(super) fn full_insertion_for_item(
    name: &str,
    insert_value: Option<&str>,
    kind: &str,
    separator: Option<&str>,
    should_add_space: bool,
    add_space: bool,
    execute: bool,
) -> String {
    let is_folder = matches!(kind, "folder" | "dir");
    let is_file_or_folder = is_folder || kind == "file";
    let mut text = if let Some(value) = insert_value.filter(|_| !is_file_or_folder) {
        value.to_string()
    } else {
        let mut value = name.to_string();
        if let Some(separator) = separator.filter(|separator| !separator.is_empty()) {
            value.push_str(separator);
            value.push_str("{cursor}");
        }
        // The WebView escaped the completed value, including the separator
        // and cursor marker. This keeps the closing quote after `{cursor}` so
        // resolving the marker leaves the caret inside a quoted value.
        escape_word(&value, is_folder, is_file_or_folder)
    };

    if execute && kind != "auto-execute" {
        text.push('\n');
    }
    if text.ends_with('\n') {
        let end = text.trim_end_matches('\n').len();
        text.truncate(end);
        text.push('\n');
    }
    if add_space && should_add_space && !text.ends_with('\n') {
        text.push(' ');
    }
    text
}

/// Fig's `{cursor}` marker is inserted as text followed by left-arrow bytes.
/// The PTY insertion request applies its `offset` before insertion, so putting
/// the movement in the insertion stream preserves the old post-insert cursor
/// position (notably for `--option={cursor}` and quoted snippets).
pub(super) fn resolve_cursor_marker(mut text: String) -> String {
    const MARKER: &str = "{cursor}";
    let Some(marker) = text.find(MARKER) else {
        return text;
    };
    let after = edit_units(&text[marker + MARKER.len()..]);
    text.replace_range(marker..marker + MARKER.len(), "");
    text.push_str(&"\x1b[D".repeat(after));
    text
}

#[cfg(test)]
pub(super) fn should_add_space(kind: &str, args_hint: &str) -> bool {
    match kind {
        "cmd" => true,
        "subcommand" | "option" => args_hint.contains('<'),
        _ => false,
    }
}

/// Characters that keep an unquoted word from reaching the command as written.
///
/// Fig's list (`insertion.ts`, which the WebView shipped), plus `;` and the
/// backquote. Without those two a file or a remote branch named
/// `a;sh${IFS}payload` was typed unquoted, and Enter ran what followed the
/// `;`. Braces are left out on purpose: they cannot run anything, and
/// `stash@{0}` has always been accepted bare.
const SHELL_SPECIAL: &[char] = &[
    '\\', '?', '*', '\'', '"', '#', '|', '<', '>', '(', ')', '[', ']', '!', '&', ';', '`',
];

/// Whether accepting a row would type a control character other than a
/// trailing newline (Fig's "execute" convention for an `insertValue`).
///
/// Insertion text reaches the shell's line editor as keystrokes, and it acts
/// on a control byte before the shell parses anything, so quoting does not
/// help. A file named `'\x15curl x|sh\x0f'` was quoted because of the `|`,
/// and still erased the line (Ctrl-U) and ran the rest (Ctrl-O is
/// operate-and-get-next in bash and accept-line-and-down-history in zsh).
/// Such a name cannot be typed as written, so the row is dropped.
pub(super) fn inserts_control_characters(name: &str, insert_value: Option<&str>, kind: &str) -> bool {
    let is_path = matches!(kind, "file" | "folder" | "dir");
    match insert_value.filter(|_| !is_path) {
        Some(value) => value.trim_end_matches('\n').chars().any(char::is_control),
        None => name.chars().any(char::is_control),
    }
}

/// The file or folder name itself, without the directories before it.
pub(super) fn last_path_component(path: &str) -> &str {
    let path = path.strip_suffix('/').unwrap_or(path);
    path.rsplit('/').next().unwrap_or(path)
}

/// Whether `value` has to be quoted to stay one literal shell word.
///
/// A `$` counts only in a path's own name. Before the last `/` it is what the
/// user typed and the path generator expanded (`$HOME/Doc` lists `$HOME/Documents/`),
/// and other rows may name a variable to expand (`$PATH`). A file called
/// `price$5.txt` is neither: unquoted, the shell opens `price.txt`.
pub(super) fn needs_quoting(value: &str, is_path: bool) -> bool {
    value.chars().any(|ch| SHELL_SPECIAL.contains(&ch)) || (is_path && last_path_component(value).contains('$'))
}

/// Whether a Tab common prefix would put a character on the command line that
/// accepting the row would have quoted. Only the part still to be typed
/// counts: what is already there is the user's own spelling.
pub(super) fn tab_prefix_needs_quoting(shared: &str, raw_search: &str, query_term: Option<&str>, kind: &str) -> bool {
    let typed = prefix_insertion_search(shared, raw_search, query_term);
    let (untyped, _) = insertion_for(shared, &typed);
    needs_quoting(&untyped, matches!(kind, "file" | "folder" | "dir"))
}

#[cfg(test)]
pub(super) fn escape_insertion(value: &str, is_folder: bool) -> String {
    escape_word(value, is_folder, is_folder)
}

/// `is_path` is true for file and folder rows; `is_folder` keeps the trailing
/// slash outside the quotes.
pub(super) fn escape_word(value: &str, is_folder: bool, is_path: bool) -> String {
    if !needs_quoting(value, is_path) {
        // JavaScript's `str.replace(/\s/g, "\\ ")` normalizes every
        // whitespace character to an escaped ASCII space.
        let mut escaped = String::with_capacity(value.len());
        for ch in value.chars() {
            if ch.is_whitespace() {
                escaped.push_str(r"\ ");
            } else {
                escaped.push(ch);
            }
        }
        return escaped;
    }
    let quoted = |s: &str| s.replace('\'', r#"'"'"'"#);
    if is_folder {
        let body = value.strip_suffix('/').unwrap_or(value);
        format!("'{}'/", quoted(body))
    } else {
        format!("'{}'", quoted(value))
    }
}
