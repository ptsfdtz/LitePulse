use std::sync::LazyLock;

// Keep the UI and background sensor workers in the same language for this run.
static CHINESE: LazyLock<bool> = LazyLock::new(|| is_chinese(sys_locale::get_locale().as_deref()));

fn is_chinese(locale: Option<&str>) -> bool {
    locale
        .and_then(|tag| tag.trim().split(['-', '_', '.', '@']).next())
        .is_some_and(|lang| lang.eq_ignore_ascii_case("zh"))
}

pub fn chinese() -> bool {
    *CHINESE
}

pub fn tr(zh: &'static str, en: &'static str) -> &'static str {
    if chinese() { zh } else { en }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_chinese_regions_scripts_and_posix_locales() {
        for tag in [
            "zh",
            "zh-CN",
            "zh-Hant-TW",
            "zh-HK",
            "ZH_hans_SG",
            "zh_CN.UTF-8",
        ] {
            assert!(is_chinese(Some(tag)), "{tag}");
        }
    }

    #[test]
    fn defaults_to_english_for_other_or_missing_languages() {
        for tag in ["en-US", "en_CN", "ja-JP", "fr", "C", "zhx", ""] {
            assert!(!is_chinese(Some(tag)), "{tag}");
        }
        assert!(!is_chinese(None));
    }
}
