//! The contract of the router `s3`: the snapshot in `contracts/` at the root of the repository.

use x_router_s3::XS3Router;

korea_core::neutral_contract_tests!(XS3Router, snapshots: "../../contracts");

/// The objects of `x s3 ls xs3://<bucket>` have a shape in the contract: the items of `objects`
/// are the schema `S3Object`, whose kind and recovered path are schemas too. A type named `Object`
/// is read as a free-form object by the schema generator and would leave all three out.
#[test]
fn the_objects_of_ls_have_their_schemas_in_the_contract() {
    // The contract as the router builds it, which `contract_matches_the_snapshot` holds equal to
    // the snapshot in `contracts/`.
    let canonical = korea_core::neutral::contract::canonical::<XS3Router>().expect("it builds");
    let contract: serde_json::Value =
        serde_json::from_str(&canonical.compact()).expect("it is JSON");
    let schemas = &contract["components"]["schemas"];

    assert_eq!(
        schemas["S3LsResponse"]["properties"]["objects"]["items"]["$ref"],
        "#/components/schemas/S3Object"
    );
    let object = &schemas["S3Object"]["properties"];
    for field in [
        "key",
        "kind",
        "version",
        "size",
        "stored_size",
        "author",
        "written",
        "etag",
        "recovered",
    ] {
        assert!(!object[field].is_null(), "S3Object has no field {field}");
    }
    assert!(!schemas["S3ObjectKind"].is_null());
    assert!(!schemas["S3RecoveredPath"].is_null());
}
