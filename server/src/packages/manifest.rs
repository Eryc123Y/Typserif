use serde::Deserialize;

#[derive(Deserialize)]
pub struct Manifest {
    pub package: PackageMeta,
    #[serde(default)]
    pub template: Option<TemplateMeta>,
    #[serde(default)]
    pub tool: ToolSections,
}

#[derive(Deserialize, Default)]
pub struct ToolSections {
    #[serde(default)]
    pub typserif: Option<TypserifSettings>,
}

#[derive(Deserialize, Default)]
pub struct TypserifSettings {
    #[serde(default, rename = "display-name")]
    pub display_name: Option<String>,
}

const MAX_DISPLAY_NAME_LENGTH: usize = 100;

impl Manifest {
    pub fn display_name(&self) -> Option<String> {
        let name = self.tool.typserif.as_ref()?.display_name.as_deref()?.trim();
        (!name.is_empty()).then(|| name.chars().take(MAX_DISPLAY_NAME_LENGTH).collect())
    }
}

#[derive(Deserialize)]
pub struct PackageMeta {
    pub name: String,
    pub version: String,
    pub entrypoint: Option<String>,
    pub description: Option<String>,
    #[serde(default)]
    pub authors: Vec<String>,
    #[serde(default)]
    pub categories: Vec<String>,
    #[serde(default)]
    pub disciplines: Vec<String>,
    #[serde(default)]
    pub keywords: Vec<String>,
}

#[derive(Deserialize)]
pub struct TemplateMeta {
    pub path: String,
    pub entrypoint: String,
    #[serde(default)]
    pub thumbnail: Option<String>,
}

pub fn clean_path(path: &str) -> &str {
    path.trim_start_matches("./").trim_matches('/')
}

impl TemplateMeta {
    pub fn check_files(&self, paths: &[&str]) -> Result<(), String> {
        let folder = clean_path(&self.path);
        let entrypoint = format!("{folder}/{}", clean_path(&self.entrypoint));
        if folder.is_empty() || !paths.contains(&entrypoint.as_str()) {
            return Err(format!("The [template] section needs a main file at {entrypoint}, which is not in the project"));
        }
        match &self.thumbnail {
            Some(thumbnail) if !paths.contains(&clean_path(thumbnail)) => {
                Err(format!("The template thumbnail {thumbnail} is not in the project"))
            }
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn templates_need_their_main_file_and_thumbnail() {
        let manifest: Manifest = toml::from_str(
            "[package]\nname = \"thesis\"\nversion = \"1.0.0\"\n\n[template]\npath = \"./template\"\nentrypoint = \"main.typ\"\nthumbnail = \"thumbnail.png\"",
        )
        .unwrap();
        let template = manifest.template.unwrap();
        assert!(template.check_files(&["template/main.typ", "thumbnail.png"]).is_ok());
        assert!(template.check_files(&["template/main.typ"]).is_err());
        assert!(template.check_files(&["main.typ", "thumbnail.png"]).is_err());
    }

    #[test]
    fn reads_the_display_name_from_the_tool_section() {
        let base = "[package]\nname = \"thesis\"\nversion = \"1.0.0\"\n";
        let named: Manifest = toml::from_str(&format!("{base}\n[tool.typserif]\ndisplay-name = \"  Master's Thesis \"")).unwrap();
        assert_eq!(named.display_name().as_deref(), Some("Master's Thesis"));
        let blank: Manifest = toml::from_str(&format!("{base}\n[tool.typserif]\ndisplay-name = \" \"\n[tool.other]\nkey = 1")).unwrap();
        assert_eq!(blank.display_name(), None);
        let plain: Manifest = toml::from_str(base).unwrap();
        assert_eq!(plain.display_name(), None);
    }
}
