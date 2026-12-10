use std::ffi::{c_char, c_void};
use std::sync::OnceLock;

use two_face::re_exports::syntect::parsing::{ParseState, ScopeStack, SyntaxSet};

type EmitRun = unsafe extern "C" fn(usize, usize, u8, *mut c_void);

fn syntax_set() -> &'static SyntaxSet {
    static SYNTAXES: OnceLock<SyntaxSet> = OnceLock::new();
    SYNTAXES.get_or_init(two_face::syntax::extra_newlines)
}

fn category(scopes: &ScopeStack) -> u8 {
    let path = scopes
        .as_slice()
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase();

    if path.contains("comment") {
        6 // muted italic
    } else if path.contains("string") || path.contains("constant.character") {
        3 // good
    } else if path.contains("constant.numeric") || path.contains("constant.language") {
        4 // warning
    } else if path.contains("entity.name.function")
        || path.contains("support.function")
        || path.contains("meta.function-call")
    {
        2 // app text, semibold
    } else if path.contains("property") || path.contains("meta.object-literal.key") {
        4 // warning
    } else if path.contains("keyword")
        || path.contains("storage")
        || path.contains("entity.name.type")
        || path.contains("support.type")
        || path.contains("entity.name.tag")
        || path.contains("entity.other.attribute-name")
    {
        1 // brand bright
    } else if path.contains("variable") {
        0 // app text
    } else if path.contains("punctuation") || path.contains("operator") || path.contains("meta") {
        5 // muted
    } else {
        0 // inherited code text
    }
}

/// Syntax spans use UTF-8 offsets so GPUI can shape the original source directly.
pub fn spans(code: &str, language: &str) -> Vec<(std::ops::Range<usize>, u8)> {
    let language = language.trim().to_ascii_lowercase();
    let alias = match language.as_str() {
        "js" => "javascript",
        "ts" => "typescript",
        "py" => "python",
        "sh" | "shell" => "bash",
        "cs" | "csharp" => "c#",
        "yml" => "yaml",
        other => other,
    };
    let syntaxes = syntax_set();
    let Some(syntax) = syntaxes.find_syntax_by_token(alias) else {
        return Vec::new();
    };
    let mut parser = ParseState::new(syntax);
    let mut scopes = ScopeStack::new();
    let mut offset = 0;
    let mut spans = Vec::new();
    for line in code.split_inclusive('\n') {
        if let Ok(operations) = parser.parse_line(line, syntaxes) {
            let mut start = 0;
            for (end, operation) in operations {
                let end = end.min(line.len());
                if end > start {
                    let style = category(&scopes);
                    if style != 0 {
                        spans.push((offset + start..offset + end, style));
                    }
                }
                let _ = scopes.apply(&operation);
                start = end;
            }
            if start < line.len() {
                let style = category(&scopes);
                if style != 0 {
                    spans.push((offset + start..offset + line.len(), style));
                }
            }
        }
        offset += line.len();
    }
    spans
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn superior_teams_highlight_code(
    code: *const c_char,
    code_length: usize,
    language: *const c_char,
    emit: EmitRun,
    user_data: *mut c_void,
) {
    if code.is_null() || language.is_null() {
        return;
    }
    let bytes = unsafe { std::slice::from_raw_parts(code.cast::<u8>(), code_length) };
    let code = String::from_utf8_lossy(bytes);
    let language = unsafe { std::ffi::CStr::from_ptr(language) }.to_string_lossy();
    for (span, style) in spans(&code, &language) {
        let start = code[..span.start].encode_utf16().count();
        let length = code[span].encode_utf16().count();
        unsafe { emit(start, length, style, user_data) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    unsafe extern "C" fn collect_run(
        start: usize,
        length: usize,
        category: u8,
        user_data: *mut c_void,
    ) {
        let runs = unsafe { &mut *user_data.cast::<Vec<(usize, usize, u8)>>() };
        runs.push((start, length, category));
    }

    #[test]
    fn rust_code_produces_semantic_token_ranges() {
        let code = "fn hello() {\n    println!(\"hello\");\n}\n";
        let language = std::ffi::CString::new("rust").unwrap();
        let mut runs: Vec<(usize, usize, u8)> = Vec::new();
        unsafe {
            superior_teams_highlight_code(
                code.as_ptr().cast(),
                code.len(),
                language.as_ptr(),
                collect_run,
                (&mut runs as *mut Vec<(usize, usize, u8)>).cast(),
            );
        }

        assert!(
            !runs.is_empty(),
            "known Rust language should produce color runs"
        );
        assert!(
            runs.iter().any(|run| run.2 == 1),
            "keywords should use the brand token"
        );
        assert!(
            runs.iter().any(|run| run.2 == 3),
            "string literals should use the good token"
        );
    }

    #[test]
    fn tauri_language_set_and_aliases_are_available() {
        for language in [
            "bash",
            "csharp",
            "css",
            "go",
            "java",
            "javascript",
            "json",
            "python",
            "rust",
            "sql",
            "typescript",
            "xml",
            "html",
            "sh",
            "shell",
            "py",
            "ts",
            "js",
            "cs",
        ] {
            let alias = match language {
                "js" => "javascript",
                "ts" => "typescript",
                "py" => "python",
                "sh" | "shell" => "bash",
                "cs" | "csharp" => "c#",
                other => other,
            };
            assert!(
                syntax_set().find_syntax_by_token(alias).is_some(),
                "missing syntax grammar for {language} (resolved as {alias})"
            );
        }
    }
}
