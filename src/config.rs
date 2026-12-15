use serde::Serialize;
use std::env;
use std::path::PathBuf;
use url::Url;

#[derive(Debug, Clone)]
pub struct Config {
    pub admin_password: String,
    pub database_path: PathBuf,
    pub port: u16,
    pub gateway_api_key: Option<String>,
}

impl Config {
    pub fn from_env() -> Result<Self, String> {
        let admin_password = env::var("ADMIN_PASSWORD")
            .unwrap_or_default()
            .trim()
            .to_string();
        if admin_password.is_empty() {
            return Err("ADMIN_PASSWORD environment variable is required and must not be empty".into());
        }

        let database_path = env::var("DATABASE_PATH")
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| "./data/gateway.db".to_string());

        let port = match env::var("PORT") {
            Ok(raw) if !raw.trim().is_empty() => raw
                .trim()
                .parse::<u16>()
                .map_err(|_| format!("Invalid PORT value: {raw}"))?,
            _ => 8080,
        };

        let gateway_api_key = env::var("GATEWAY_API_KEY")
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty());

        Ok(Self {
            admin_password,
            database_path: PathBuf::from(database_path),
            port,
            gateway_api_key,
        })
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ProviderPreset {
    pub id: &'static str,
    pub display_name: &'static str,
    pub default_base_url: &'static str,
    pub example_model: &'static str,
    pub key_optional: bool,
    pub needs_account_id: bool,
    pub docs_hint: &'static str,
}

pub const BUILTIN_PRESETS: &[ProviderPreset] = &[
    ProviderPreset {
        id: "groq",
        display_name: "Groq",
        default_base_url: "https://api.groq.com/openai/v1",
        example_model: "llama-3.3-70b-versatile",
        key_optional: false,
        needs_account_id: false,
        docs_hint: "سریع‌ترین مدل‌های Llama/Qwen با پلن رایگان روزانه",
    },
    ProviderPreset {
        id: "gemini",
        display_name: "Google Gemini (AI Studio)",
        default_base_url: "https://generativelanguage.googleapis.com/v1beta/openai",
        example_model: "gemini-2.5-flash",
        key_optional: false,
        needs_account_id: false,
        docs_hint: "مدل‌های Gemini Flash و Gemma با کانتکست بسیار بالا",
    },
    ProviderPreset {
        id: "openrouter",
        display_name: "OpenRouter",
        default_base_url: "https://openrouter.ai/api/v1",
        example_model: "openrouter/free",
        key_optional: false,
        needs_account_id: false,
        docs_hint: "تجمیع‌کننده مدل‌های متنوع با پسوند :free و روتر openrouter/free",
    },
    ProviderPreset {
        id: "cloudflare",
        display_name: "Cloudflare Workers AI",
        default_base_url: "https://api.cloudflare.com/client/v4/accounts/{ACCOUNT_ID}/ai/v1",
        example_model: "@cf/meta/llama-3.3-70b-instruct-fp8",
        key_optional: false,
        needs_account_id: true,
        docs_hint: "۱۰٬۰۰۰ Neuron رایگان روزانه — Account ID را جایگزین کنید",
    },
    ProviderPreset {
        id: "pollinations",
        display_name: "Pollinations.ai",
        default_base_url: "https://text.pollinations.ai/openai",
        example_model: "openai",
        key_optional: true,
        needs_account_id: false,
        docs_hint: "بدون نیاز اجباری به کلید برای استفاده پایه (یا با کلید برای سقف بیشتر)",
    },
    ProviderPreset {
        id: "custom",
        display_name: "Custom OpenAI-Compatible",
        default_base_url: "",
        example_model: "gpt-4o-mini",
        key_optional: true,
        needs_account_id: false,
        docs_hint: "هر سرویس سازگار با OpenAI API (Ollama، vLLM، Together، Fireworks و...)",
    },
];

pub fn builtin_presets() -> &'static [ProviderPreset] {
    BUILTIN_PRESETS
}

pub fn is_valid_provider_id(provider: &str) -> bool {
    BUILTIN_PRESETS.iter().any(|p| p.id == provider)
}

pub fn is_builtin_non_custom_provider(provider: &str) -> bool {
    provider != "custom" && is_valid_provider_id(provider)
}

pub fn validate_http_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Base URL cannot be empty".into());
    }
    if trimmed.contains("{ACCOUNT_ID}") {
        return Err("Replace {ACCOUNT_ID} with your actual Cloudflare Account ID".into());
    }
    let parsed = Url::parse(trimmed).map_err(|e| format!("Invalid Base URL: {e}"))?;
    match parsed.scheme() {
        "http" | "https" => {}
        scheme => {
            return Err(format!(
                "Unsupported URL scheme '{scheme}'; only http and https are allowed"
            ))
        }
    }
    if parsed.host_str().is_none() {
        return Err("Base URL must include a host".into());
    }
    Ok(trimmed.trim_end_matches('/').to_string())
}

pub fn mask_secret(secret: &str) -> String {
    let trimmed = secret.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() <= 8 {
        return "••••••••".to_string();
    }
    let prefix: String = chars[..4].iter().collect();
    let suffix: String = chars[chars.len() - 4..].iter().collect();
    format!("{prefix}••••{suffix}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_http_and_https_urls_only() {
        assert_eq!(
            validate_http_url("https://api.groq.com/openai/v1/").unwrap(),
            "https://api.groq.com/openai/v1"
        );
        assert_eq!(
            validate_http_url("http://127.0.0.1:11434/v1").unwrap(),
            "http://127.0.0.1:11434/v1"
        );
        assert!(validate_http_url("file:///etc/passwd").is_err());
        assert!(validate_http_url("ftp://example.com").is_err());
        assert!(validate_http_url("https://api.cloudflare.com/client/v4/accounts/{ACCOUNT_ID}/ai/v1").is_err());
        assert!(validate_http_url("").is_err());
    }

    #[test]
    fn masks_secrets_safely() {
        assert_eq!(mask_secret(""), "");
        assert_eq!(mask_secret("short"), "••••••••");
        assert_eq!(mask_secret("demo_1234567890abcdef"), "demo••••cdef");
    }

    #[test]
    fn custom_is_excluded_from_non_custom_providers() {
        assert!(is_valid_provider_id("custom"));
        assert!(!is_builtin_non_custom_provider("custom"));
        assert!(is_builtin_non_custom_provider("groq"));
        assert!(is_builtin_non_custom_provider("openrouter"));
        assert!(!is_builtin_non_custom_provider("unknown"));
    }
}
