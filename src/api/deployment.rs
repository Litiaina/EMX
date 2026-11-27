#[cfg(test)]
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;

const DEFAULT_PRIMARY: &str = "#39458e";
const DEFAULT_SIDEBAR: &str = "#242a40";
const DEFAULT_DISPLAY_NAME: &str = crate::origin::DISPLAY_NAME;
const DEFAULT_SUBTITLE: &str = crate::origin::FULL_NAME;
const FORMER_DISPLAY_NAME: &str = "MX Origin";
const FORMER_SUBTITLE: &str = "Litiaina's Digital Workplace Platform";
const DEFAULT_LOGO_URL: &str = "images/system-icon.png";
#[cfg(test)]
const LEGACY_DGS_SUBTITLE: &str = "DGS Information System";
#[cfg(test)]
const IDENTITY_DEFAULTS_VERSION: i64 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct BrandingConfig {
    pub display_name: String,
    pub subtitle: String,
    pub organization_name: String,
    pub logo_url: String,
}

impl Default for BrandingConfig {
    fn default() -> Self {
        Self {
            display_name: DEFAULT_DISPLAY_NAME.to_string(),
            subtitle: DEFAULT_SUBTITLE.to_string(),
            organization_name: String::new(),
            logo_url: DEFAULT_LOGO_URL.to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppearanceConfig {
    pub preset: String,
    pub primary_color: String,
    pub sidebar_color: String,
    pub radius: String,
    pub density: String,
    pub default_theme: String,
    pub content_width: String,
    pub font_family: String,
    pub font_size_px: u16,
}

impl Default for AppearanceConfig {
    fn default() -> Self {
        Self {
            preset: "origin".to_string(),
            primary_color: DEFAULT_PRIMARY.to_string(),
            sidebar_color: DEFAULT_SIDEBAR.to_string(),
            radius: "subtle".to_string(),
            density: "normal".to_string(),
            default_theme: "light".to_string(),
            content_width: "wide".to_string(),
            font_family: "system".into(),
            font_size_px: 16,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct TerminologyConfig {
    pub record_singular: String,
    pub record_plural: String,
    pub dashboard_label: String,
    pub administration_label: String,
}

impl Default for TerminologyConfig {
    fn default() -> Self {
        Self {
            record_singular: "Record".to_string(),
            record_plural: "Records".to_string(),
            dashboard_label: "Dashboard".to_string(),
            administration_label: "Administration".to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct NavigationConfig {
    pub show_dashboard: bool,
    pub show_records: bool,
    pub show_quick_actions: bool,
    pub default_workspace: String,
}

impl Default for NavigationConfig {
    fn default() -> Self {
        Self {
            show_dashboard: true,
            show_records: true,
            show_quick_actions: true,
            default_workspace: "dashboard".to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct CollaborationConfig {
    pub message_page_size: usize,
}

impl Default for CollaborationConfig {
    fn default() -> Self {
        Self {
            message_page_size: 256,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct UploadSettings {
    pub record_max_size_mb: Option<usize>,
    pub collaboration_max_size_mb: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct DeploymentConfig {
    pub branding: BrandingConfig,
    pub appearance: AppearanceConfig,
    pub terminology: TerminologyConfig,
    pub navigation: NavigationConfig,
    pub collaboration: CollaborationConfig,
    pub uploads: UploadSettings,
}

#[derive(Debug, Deserialize)]
pub struct SaveDeploymentConfigRequest {
    pub config: Value,
}

#[cfg(test)]
fn deployment_table_has_column(
    connection: &Connection,
    column_name: &str,
) -> rusqlite::Result<bool> {
    Ok(connection
        .prepare("PRAGMA table_info(mx_deployment_config)")?
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<rusqlite::Result<Vec<_>>>()?
        .iter()
        .any(|name| name == column_name))
}

#[cfg(test)]
pub(crate) fn ensure_deployment_schema(connection: &Connection) -> rusqlite::Result<()> {
    if crate::db::schema::initialized(connection) {
        return Ok(());
    }
    let default_json =
        serde_json::to_string(&DeploymentConfig::default()).unwrap_or_else(|_| "{}".to_string());

    connection.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS mx_deployment_config (
            id                        INTEGER PRIMARY KEY NOT NULL CHECK(id = 1),
            revision                  INTEGER NOT NULL DEFAULT 0 CHECK(revision >= 0),
            config_json               TEXT NOT NULL,
            updated_at                INTEGER NOT NULL DEFAULT 0,
            identity_defaults_version INTEGER NOT NULL DEFAULT 1
        );
        CREATE TABLE IF NOT EXISTS mx_branding_assets (
            asset_key   TEXT PRIMARY KEY NOT NULL,
            object_key  TEXT NOT NULL,
            file_name   TEXT NOT NULL,
            mime_type   TEXT NOT NULL,
            size        INTEGER NOT NULL,
            updated_at  INTEGER NOT NULL,
            updated_by  TEXT NOT NULL
        );
        "#,
    )?;

    if !deployment_table_has_column(connection, "identity_defaults_version")? {
        let alter_result = connection.execute(
            "ALTER TABLE mx_deployment_config ADD COLUMN identity_defaults_version INTEGER NOT NULL DEFAULT 0",
            [],
        );
        if let Err(error) = alter_result
            && !deployment_table_has_column(connection, "identity_defaults_version")?
        {
            return Err(error);
        }
    }

    connection.execute(
        r#"
        INSERT OR IGNORE INTO mx_deployment_config (
            id, revision, config_json, updated_at, identity_defaults_version
        ) VALUES (1, 0, ?1, 0, ?2)
        "#,
        params![default_json, IDENTITY_DEFAULTS_VERSION],
    )?;

    migrate_legacy_identity(connection)?;

    Ok(())
}

#[cfg(test)]
/// Remove the government-specific identity that shipped in pre-1.0 development
/// builds. The version marker makes this a one-time data migration: once an
/// installation has been checked, administrators remain free to configure any
/// identity (including these exact strings) without MX rewriting it later.
fn migrate_legacy_identity(connection: &Connection) -> rusqlite::Result<()> {
    let (version, config_text): (i64, String) = connection.query_row(
        "SELECT identity_defaults_version, config_json FROM mx_deployment_config WHERE id = 1",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;

    if version >= IDENTITY_DEFAULTS_VERSION {
        return Ok(());
    }

    let migrated_config = serde_json::from_str::<DeploymentConfig>(&config_text)
        .ok()
        .filter(|config| {
            config
                .branding
                .display_name
                .trim()
                .eq_ignore_ascii_case(DEFAULT_DISPLAY_NAME)
                && config
                    .branding
                    .subtitle
                    .trim()
                    .eq_ignore_ascii_case(LEGACY_DGS_SUBTITLE)
        })
        .and_then(|mut config| {
            config.branding.subtitle = DEFAULT_SUBTITLE.to_string();
            config.branding.organization_name.clear();
            config.branding.logo_url = DEFAULT_LOGO_URL.to_string();
            serde_json::to_string(&normalize_config(config)).ok()
        });

    if let Some(config_text) = migrated_config {
        connection.execute(
            r#"
            UPDATE mx_deployment_config
            SET revision = revision + 1,
                config_json = ?1,
                updated_at = CAST(STRFTIME('%s','now') AS INTEGER) * 1000,
                identity_defaults_version = ?2
            WHERE id = 1 AND identity_defaults_version < ?2
            "#,
            params![config_text, IDENTITY_DEFAULTS_VERSION],
        )?;
    } else {
        connection.execute(
            "UPDATE mx_deployment_config SET identity_defaults_version = ?1 WHERE id = 1 AND identity_defaults_version < ?1",
            params![IDENTITY_DEFAULTS_VERSION],
        )?;
    }

    Ok(())
}

fn clean_text(value: String, fallback: &str, max_len: usize) -> String {
    let clean = value
        .chars()
        .filter(|ch| !ch.is_control())
        .collect::<String>()
        .trim()
        .to_string();

    if clean.is_empty() {
        fallback.to_string()
    } else {
        clean.chars().take(max_len).collect()
    }
}

fn clean_optional_text(value: String, max_len: usize) -> String {
    value
        .chars()
        .filter(|ch| !ch.is_control())
        .collect::<String>()
        .trim()
        .chars()
        .take(max_len)
        .collect()
}

fn valid_hex_color(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 7
        && bytes.first() == Some(&b'#')
        && bytes[1..].iter().all(|byte| byte.is_ascii_hexdigit())
}

fn clean_hex_color(value: String, fallback: &str) -> String {
    let value = value.trim().to_ascii_lowercase();
    if valid_hex_color(&value) {
        value
    } else {
        fallback.to_string()
    }
}

fn clean_logo_url(value: String) -> String {
    let value = clean_optional_text(value, 512);
    if value.is_empty()
        || value.starts_with('/')
        || value.starts_with("images/")
        || value.starts_with("./")
        || value.starts_with("https://")
        || value.starts_with("http://")
    {
        value
    } else {
        String::new()
    }
}

pub(crate) fn valid_font_family(value: &str) -> bool {
    matches!(value, "system" | "humanist" | "verdana" | "serif" | "mono")
}

pub(crate) fn valid_corner_style(value: &str) -> bool {
    matches!(value, "square" | "subtle" | "rounded" | "soft")
}

pub(crate) fn normalize_config(mut config: DeploymentConfig) -> DeploymentConfig {
    // Read older installations with stock branding without rewriting settings
    // or changing an organization's custom name, subtitle, or logo.
    if config.branding.display_name == FORMER_DISPLAY_NAME
        && config.branding.organization_name.trim().is_empty()
    {
        match config.branding.subtitle.as_str() {
            FORMER_SUBTITLE | DEFAULT_SUBTITLE => {
                config.branding.display_name = DEFAULT_DISPLAY_NAME.into();
                config.branding.subtitle = DEFAULT_SUBTITLE.into();
            }
            _ => {}
        }
    }
    config.branding.display_name =
        clean_text(config.branding.display_name, DEFAULT_DISPLAY_NAME, 80);
    config.branding.subtitle = clean_text(config.branding.subtitle, DEFAULT_SUBTITLE, 160);
    config.branding.organization_name = clean_optional_text(config.branding.organization_name, 120);
    config.branding.logo_url = clean_logo_url(config.branding.logo_url);

    config.appearance.preset = match config.appearance.preset.as_str() {
        "origin" | "sage" | "blue" | "emerald" | "violet" | "amber" | "rose" | "slate" | "teal"
        | "ocean" | "copper" | "berry" | "olive" | "crimson" | "custom" => config.appearance.preset,
        _ => "origin".to_string(),
    };

    config.appearance.primary_color =
        clean_hex_color(config.appearance.primary_color, DEFAULT_PRIMARY);
    config.appearance.sidebar_color =
        clean_hex_color(config.appearance.sidebar_color, DEFAULT_SIDEBAR);

    if matches!(
        (
            config.appearance.preset.as_str(),
            config.appearance.primary_color.as_str(),
            config.appearance.sidebar_color.as_str()
        ),
        ("sage", "#c94128", "#253429") | ("origin", "#006bb8", "#202020")
    ) {
        config.appearance.preset = "origin".into();
        config.appearance.primary_color = DEFAULT_PRIMARY.into();
        config.appearance.sidebar_color = DEFAULT_SIDEBAR.into();
    }

    if !valid_corner_style(&config.appearance.radius) {
        config.appearance.radius = "rounded".into();
    }
    if !valid_font_family(&config.appearance.font_family) {
        config.appearance.font_family = "system".into();
    }
    config.appearance.font_size_px = config.appearance.font_size_px.clamp(10, 32);

    config.appearance.density = match config.appearance.density.as_str() {
        "compact" | "normal" | "comfortable" => config.appearance.density,
        _ => "normal".to_string(),
    };

    config.appearance.default_theme = match config.appearance.default_theme.as_str() {
        "light" | "dark" | "system" => config.appearance.default_theme,
        _ => "light".to_string(),
    };

    config.appearance.content_width = match config.appearance.content_width.as_str() {
        "standard" | "wide" | "full" => config.appearance.content_width,
        _ => "wide".to_string(),
    };

    config.terminology.record_singular =
        clean_text(config.terminology.record_singular, "Record", 48);
    config.terminology.record_plural = clean_text(config.terminology.record_plural, "Records", 48);
    config.terminology.dashboard_label =
        clean_text(config.terminology.dashboard_label, "Dashboard", 48);
    config.terminology.administration_label = clean_text(
        config.terminology.administration_label,
        "Administration",
        48,
    );

    config.navigation.default_workspace = match config.navigation.default_workspace.as_str() {
        "dashboard" if config.navigation.show_dashboard => "dashboard".to_string(),
        "records" if config.navigation.show_records => "records".to_string(),
        _ if config.navigation.show_dashboard => "dashboard".to_string(),
        _ if config.navigation.show_records => "records".to_string(),
        _ => "dashboard".to_string(),
    };

    // At least one ordinary workspace must remain visible.
    if !config.navigation.show_dashboard && !config.navigation.show_records {
        config.navigation.show_dashboard = true;
        config.navigation.default_workspace = "dashboard".to_string();
    }

    config.collaboration.message_page_size = config.collaboration.message_page_size.clamp(32, 512);

    config
}

#[cfg(test)]
pub(crate) fn read_config(
    connection: &Connection,
) -> rusqlite::Result<(i64, DeploymentConfig, i64)> {
    ensure_deployment_schema(connection)?;

    let (revision, text, updated_at): (i64, String, i64) = connection.query_row(
        "SELECT revision, config_json, updated_at FROM mx_deployment_config WHERE id = 1",
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;

    let config = serde_json::from_str::<DeploymentConfig>(&text)
        .map(normalize_config)
        .unwrap_or_default();

    Ok((revision, config, updated_at))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn former_default_branding_reads_as_emx_and_keeps_the_uploaded_logo() {
        let mut legacy = DeploymentConfig::default();
        legacy.branding.display_name = FORMER_DISPLAY_NAME.into();
        legacy.branding.subtitle = FORMER_SUBTITLE.into();
        legacy.branding.logo_url = "/mx/v1/deployment/logo".into();

        let updated = normalize_config(legacy.clone());
        assert_eq!(updated.branding.display_name, "EMX");
        assert_eq!(updated.branding.subtitle, "Extended Modular eXchange");
        assert_eq!(updated.branding.logo_url, legacy.branding.logo_url);

        legacy.branding.organization_name = "Example Organization".into();
        let custom = normalize_config(legacy);
        assert_eq!(custom.branding.display_name, FORMER_DISPLAY_NAME);
        assert_eq!(custom.branding.subtitle, FORMER_SUBTITLE);
        assert_eq!(custom.branding.organization_name, "Example Organization");
    }

    #[test]
    fn product_theme_defaults_do_not_replace_saved_organization_appearance() {
        let defaults = DeploymentConfig::default();
        assert_eq!(defaults.appearance.preset, "origin");
        assert_eq!(defaults.appearance.primary_color, "#39458e");
        assert_eq!(defaults.appearance.sidebar_color, "#242a40");
        let mut legacy = defaults.clone();
        legacy.appearance.preset = "sage".into();
        legacy.appearance.primary_color = "#c94128".into();
        legacy.appearance.sidebar_color = "#253429".into();
        let upgraded = normalize_config(legacy);
        assert_eq!(upgraded.appearance.preset, "origin");
        assert_eq!(upgraded.appearance.primary_color, "#39458e");
        assert_eq!(upgraded.appearance.sidebar_color, "#242a40");
        let connection = Connection::open_in_memory().unwrap();
        ensure_deployment_schema(&connection).unwrap();
        for (preset, primary, sidebar) in [
            ("blue", "#1d4ed8", "#0f172a"),
            ("custom", "#123456", "#654321"),
            ("sage", "#bd422b", "#263629"),
            ("origin", "#39458e", "#242a40"),
        ] {
            let mut saved = DeploymentConfig::default();
            saved.appearance.preset = preset.into();
            saved.appearance.primary_color = primary.into();
            saved.appearance.sidebar_color = sidebar.into();
            saved.appearance.radius = "rounded".into();
            connection
                .execute(
                    "UPDATE mx_deployment_config SET revision=7,config_json=?1 WHERE id=1",
                    [serde_json::to_string(&saved).unwrap()],
                )
                .unwrap();
            ensure_deployment_schema(&connection).unwrap();
            let (revision, actual, _) = read_config(&connection).unwrap();
            assert_eq!(revision, 7);
            assert_eq!(actual.appearance.preset, preset);
            assert_eq!(actual.appearance.primary_color, primary);
            assert_eq!(actual.appearance.sidebar_color, sidebar);
            assert_eq!(actual.appearance.radius, "rounded");
        }
    }

    #[test]
    fn legacy_dgs_identity_is_migrated_only_once() {
        let connection = Connection::open_in_memory().expect("open in-memory database");
        connection
            .execute_batch(
                r#"
                CREATE TABLE mx_deployment_config (
                    id          INTEGER PRIMARY KEY NOT NULL CHECK(id = 1),
                    revision    INTEGER NOT NULL DEFAULT 0 CHECK(revision >= 0),
                    config_json TEXT NOT NULL,
                    updated_at  INTEGER NOT NULL DEFAULT 0
                );
                "#,
            )
            .expect("create legacy schema");

        let mut legacy = DeploymentConfig::default();
        legacy.branding.subtitle = LEGACY_DGS_SUBTITLE.to_string();
        legacy.branding.organization_name = "DGS".to_string();
        legacy.branding.logo_url = "https://example.test/government-seal.png".to_string();
        connection
            .execute(
                "INSERT INTO mx_deployment_config (id, revision, config_json, updated_at) VALUES (1, 8, ?1, 0)",
                params![serde_json::to_string(&legacy).expect("serialize legacy config")],
            )
            .expect("insert legacy config");

        ensure_deployment_schema(&connection).expect("migrate legacy identity");
        let (revision, config, _) = read_config(&connection).expect("read migrated config");
        assert_eq!(revision, 9);
        assert_eq!(config.branding.display_name, DEFAULT_DISPLAY_NAME);
        assert_eq!(config.branding.subtitle, DEFAULT_SUBTITLE);
        assert!(config.branding.organization_name.is_empty());
        assert_eq!(config.branding.logo_url, DEFAULT_LOGO_URL);

        let mut deliberately_customized = config;
        deliberately_customized.branding.subtitle = LEGACY_DGS_SUBTITLE.to_string();
        deliberately_customized.branding.logo_url = "https://example.test/custom.png".to_string();
        connection
            .execute(
                "UPDATE mx_deployment_config SET revision = 10, config_json = ?1 WHERE id = 1",
                params![
                    serde_json::to_string(&deliberately_customized)
                        .expect("serialize customized config")
                ],
            )
            .expect("save deliberate customization");

        ensure_deployment_schema(&connection).expect("recheck current schema");
        let (revision, config, _) = read_config(&connection).expect("read customized config");
        assert_eq!(revision, 10);
        assert_eq!(config.branding.subtitle, LEGACY_DGS_SUBTITLE);
        assert_eq!(config.branding.logo_url, "https://example.test/custom.png");
    }

    #[test]
    fn collaboration_page_size_defaults_and_stays_within_safe_bounds() {
        let legacy = serde_json::from_str::<DeploymentConfig>("{}").unwrap();
        assert_eq!(
            normalize_config(legacy).collaboration.message_page_size,
            256
        );

        let mut too_small = DeploymentConfig::default();
        too_small.collaboration.message_page_size = 1;
        assert_eq!(
            normalize_config(too_small).collaboration.message_page_size,
            32
        );

        let mut too_large = DeploymentConfig::default();
        too_large.collaboration.message_page_size = 10_000;
        assert_eq!(
            normalize_config(too_large).collaboration.message_page_size,
            512
        );
    }
}
