//! MX Origin's independent identity and direct-LINK preparation.
//! The inherited named-object adapter is not an Origin storage implementation.
pub(crate) mod catalog;
pub(crate) mod link;
#[cfg(test)]
mod live_tests;

pub(crate) const PRODUCT: &str = "litiaina-mx-origin";
pub(crate) const STATUS: &str = "development-unreleased";
pub(crate) const N1_CHECKPOINT: &str = "81a6cf6e93b7cd8f973b8dfa073260bc43be057a";

pub(crate) fn status() -> serde_json::Value {
    serde_json::json!({
        "product": PRODUCT,
        "version": env!("CARGO_PKG_VERSION"),
        "status": STATUS,
        "storage_target": "N1 LINK / native NOA v2",
        "m1_required": false,
        "n1_checkpoint": N1_CHECKPOINT,
        "workspace_storage_integrated": false,
        "production_qualified": false,
        "migration_available": false,
        "release_published": false
    })
}

pub(crate) fn server_gate() -> Result<(), &'static str> {
    Err(
        "MX Origin 1.0.0 is an unreleased development system. Direct LINK workspace integration and migration are not complete. Server startup is disabled before configuration or database access; original MX deployments must remain unchanged. Use --origin-status or --origin-storage-check for preparation.",
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn identity_never_presents_inherited_mx_qualification_as_origin_readiness() {
        let status = super::status();
        assert_eq!(status["product"], "litiaina-mx-origin");
        assert_eq!(status["status"], "development-unreleased");
        for key in [
            "workspace_storage_integrated",
            "production_qualified",
            "migration_available",
            "release_published",
            "m1_required",
        ] {
            assert_eq!(status[key], false, "{key}");
        }
        assert!(super::server_gate().is_err());
    }
}
