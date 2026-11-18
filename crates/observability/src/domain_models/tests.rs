use super::metadata::AlertMetadataPatch;

#[test]
fn omitted_patch_fields_get_insert_defaults_and_stay_out_of_the_changeset() {
    let patch = AlertMetadataPatch {
        id: "alert_1".to_owned(),
        metadata: None,
        snooze: Some("{\"until\":\"tomorrow\"}".to_owned()),
        updated_by: "dashboard".to_owned(),
    };
    let (new, changeset) = patch.into_storage();
    assert_eq!(new.metadata, "{}");
    assert_eq!(new.snooze, "{\"until\":\"tomorrow\"}");
    assert_eq!(changeset.metadata, None);
}
