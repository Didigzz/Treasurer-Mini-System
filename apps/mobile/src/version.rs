//! Release metadata for desktop builds, and the installed package version on Android.

pub const VERSION_NAME: &str = "1.4.5";
pub const VERSION_CODE: i32 = 10;
pub const APP_LABEL: &str = "Boarding House Treasurer";

pub struct InstalledVersion {
    pub name: String,
    pub code: i64,
}

pub fn installed() -> Result<InstalledVersion, String> {
    #[cfg(target_os = "android")]
    {
        crate::update::install::installed_version().map_err(|err| format!("{err:?}"))
    }
    #[cfg(not(target_os = "android"))]
    {
        Ok(InstalledVersion {
            name: VERSION_NAME.to_string(),
            code: i64::from(VERSION_CODE),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest_value(key: &str) -> Option<String> {
        include_str!("../manifest.yaml").lines().find_map(|line| {
            let line = line.trim();
            line.strip_prefix(key)
                .and_then(|rest| rest.strip_prefix(':'))
                .map(|value| value.trim().to_string())
        })
    }

    #[test]
    fn manifest_matches_the_compiled_version() {
        assert_eq!(manifest_value("version_name").as_deref(), Some(VERSION_NAME));
        assert_eq!(
            manifest_value("version_code").as_deref(),
            Some(VERSION_CODE.to_string().as_str())
        );
    }
}
