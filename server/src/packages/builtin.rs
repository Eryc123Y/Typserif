//! Packages that come with the server instead of from the package registry. They live in
//! the reserved `typserif` namespace, so no account can publish over them.

use std::collections::HashMap;

use crate::packages::imports::PackageImport;

pub const NAMESPACE: &str = "typserif";

const UTILS: (&str, &str, &[(&str, &str)]) = (
    "utils",
    "0.1.0",
    &[("typst.toml", include_str!("builtin/utils/typst.toml")), ("lib.typ", include_str!("builtin/utils/lib.typ"))],
);

pub fn files(package: &PackageImport) -> Option<HashMap<String, Vec<u8>>> {
    let (name, version, files) = UTILS;
    let matches = package.namespace == NAMESPACE && package.name == name && package.version == version;
    matches.then(|| files.iter().map(|(path, text)| (path.to_string(), text.as_bytes().to_vec())).collect())
}

#[cfg(test)]
mod tests {
    use super::files;
    use crate::packages::imports::PackageImport;

    #[test]
    fn serves_only_known_versions() {
        assert!(files(&PackageImport::new("typserif", "utils", "0.1.0")).is_some_and(|files| files.contains_key("lib.typ")));
        assert!(files(&PackageImport::new("typserif", "utils", "9.9.9")).is_none());
        assert!(files(&PackageImport::new("someone", "utils", "0.1.0")).is_none());
    }
}
