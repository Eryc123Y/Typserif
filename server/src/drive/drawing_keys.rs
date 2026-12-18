use std::collections::BTreeSet;

use crate::compile::compiler::ProjectInput;
use crate::drive::drawing_images::{input_key, INPUT_SUFFIX};

const HELPER_NAME: &str = "drawing";
const LITERAL_CALL: &str = "drawing(\"";
const UTILS_IMPORT: &str = "@typserif/utils";

fn literal_paths(text: &str) -> Option<Vec<&str>> {
    let mut paths = Vec::new();
    for line in text.lines() {
        let mut calls = 0;
        let mut mentions_in_paths = 0;
        for (index, _) in line.match_indices(LITERAL_CALL) {
            let rest = &line[index + LITERAL_CALL.len()..];
            let (path, after) = rest.split_once('"')?;
            let ends_argument = after.trim_start().starts_with([')', ',']);
            if path.contains('\\') || !ends_argument {
                return None;
            }
            paths.push(path);
            calls += 1;
            mentions_in_paths += path.matches(HELPER_NAME).count();
        }
        if line.contains(UTILS_IMPORT) {
            if line.contains(" as ") {
                return None;
            }
            continue;
        }
        if line.matches(HELPER_NAME).count() - mentions_in_paths != calls {
            return None;
        }
    }
    Some(paths)
}

pub fn literal_keys(input: &ProjectInput) -> Option<BTreeSet<String>> {
    let mut keys = BTreeSet::new();
    for (path, data) in &input.files {
        if !path.ends_with(".typ") {
            continue;
        }
        let Ok(text) = std::str::from_utf8(data) else { continue };
        for drawing in literal_paths(text)? {
            let name = drawing.strip_suffix(INPUT_SUFFIX).unwrap_or(drawing);
            keys.insert(input_key(name));
        }
    }
    Some(keys)
}

#[cfg(test)]
mod tests {
    use super::literal_paths;

    #[test]
    fn reads_fixed_paths() {
        let text = "#import \"@typserif/utils:0.1.0\": drawing\n#drawing(\"Folder/Plan\", width: 50%)\n#drawing(\"/Sketch.drawing\")";
        assert_eq!(literal_paths(text), Some(vec!["Folder/Plan", "/Sketch.drawing"]));
        assert_eq!(literal_paths("#drawing(\"My drawing\")"), Some(vec!["My drawing"]));
    }

    #[test]
    fn gives_up_on_anything_else() {
        assert_eq!(literal_paths("#let name = \"Plan\"\n#drawing(name)"), None);
        assert_eq!(literal_paths("#let show-it = drawing.with(width: 50%)"), None);
        assert_eq!(literal_paths("These drawings are old."), None);
        assert_eq!(literal_paths("#drawing(\"School/\" + name)"), None);
        assert_eq!(literal_paths("#import \"@typserif/utils:0.1.0\": drawing as figure\n#figure(\"Plan\")"), None);
    }
}
