//! MX Origin's independent identity and direct-LINK preparation.
//! The inherited named-object adapter is not an Origin storage implementation.
pub(crate) mod catalog;
pub(crate) mod link;
#[cfg(test)]
mod live_tests;
pub(crate) mod postgres;
pub(crate) mod workspace;

pub(crate) const PRODUCT: &str = "litiaina-mx-origin";
pub(crate) const STATUS: &str = "development-unreleased";
pub(crate) const N1_CHECKPOINT: &str = "81a6cf6e93b7cd8f973b8dfa073260bc43be057a";

pub(crate) fn status() -> serde_json::Value {
    serde_json::json!({
        "product": PRODUCT,
        "version": env!("CARGO_PKG_VERSION"),
        "status": STATUS,
        "storage_target": "N1 LINK / native NOA v2",
        "database_target": "PostgreSQL",
        "federation_target": "Origin-owned independent N1 installations",
        "postgres_ported_areas": [
            "authentication_and_accounts", "account_security", "audit",
            "module_creation_listing_updates_and_account_grants",
            "deployment_settings_and_upload_policy", "personal_preferences",
            "field_structure_mutations_and_nonfile_archive_dependencies",
            "record_data_crud_history_restore_and_linked_calculations",
            "module_layout_and_process_configuration",
            "workflow_decisions_history_and_bounded_queues",
            "operational_books_exact_balances_and_immutable_posting"
        ],
        "postgres_workspace_integrated": false,
        "multi_instance_qualified": false,
        "federation_qualified": false,
        "first_deployment_qualified": false,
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
        "MX Origin 1.0.0 is an unreleased development system. PostgreSQL, federated LINK workspace integration and migration are not complete. Server startup is disabled before configuration or database access; original MX deployments must remain unchanged. Use --origin-status or --origin-storage-check for preparation.",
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
            "postgres_workspace_integrated",
            "multi_instance_qualified",
            "federation_qualified",
            "first_deployment_qualified",
            "production_qualified",
            "migration_available",
            "release_published",
            "m1_required",
        ] {
            assert_eq!(status[key], false, "{key}");
        }
        assert_eq!(status["database_target"], "PostgreSQL");
        assert!(status["postgres_ported_areas"].as_array().unwrap().len() >= 6);
        assert!(super::server_gate().is_err());
    }
}
