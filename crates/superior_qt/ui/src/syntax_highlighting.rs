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

fn emit_line(
    line: &str,
    line_start_utf16: usize,
    parser: &mut ParseState,
    scopes: &mut ScopeStack,
    syntax_set: &SyntaxSet,
    emit: EmitRun,
    user_data: *mut c_void,
) {
    let Ok(operations) = parser.parse_line(line, syntax_set) else {
        return;
    };

    let mut byte_start = 0usize;
    for (byte_end, operation) in operations {
        let byte_end = byte_end.min(line.len());
        if byte_end > byte_start {
            let start = line_start_utf16 + line[..byte_start].encode_utf16().count();
            let length = line[byte_start..byte_end].encode_utf16().count();
            let run_category = category(scopes);
            if run_category != 0 && length > 0 {
                unsafe { emit(start, length, run_category, user_data) };
            }
        }
        let _ = scopes.apply(&operation);
        byte_start = byte_end;
    }

    if byte_start < line.len() {
        let start = line_start_utf16 + line[..byte_start].encode_utf16().count();
        let length = line[byte_start..].encode_utf16().count();
        let run_category = category(scopes);
        if run_category != 0 && length > 0 {
            unsafe { emit(start, length, run_category, user_data) };
        }
    }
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
    let language = unsafe { std::ffi::CStr::from_ptr(language) }
        .to_string_lossy()
        .trim()
        .to_ascii_lowercase();

    let alias = match language.as_str() {
        "js" => "javascript",
        "ts" => "typescript",
        "py" => "python",
        "sh" | "shell" => "bash",
        "cs" | "csharp" => "c#",
        "html" => "html",
        "yml" => "yaml",
        other => other,
    };
    let syntaxes = syntax_set();
    let Some(syntax) = syntaxes.find_syntax_by_token(alias) else {
        return;
    };
    let mut parser = ParseState::new(syntax);
    let mut scopes = ScopeStack::new();
    let mut utf16_offset = 0usize;
    for line in code.split_inclusive('\n') {
        emit_line(
            line,
            utf16_offset,
            &mut parser,
            &mut scopes,
            syntaxes,
            emit,
            user_data,
        );
        utf16_offset += line.encode_utf16().count();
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
