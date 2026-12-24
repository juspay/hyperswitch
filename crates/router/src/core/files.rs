pub mod helpers;

use api_models::files;
use error_stack::ResultExt;

use super::{
    errors::{self, RouterResponse, RouterResult},
    utils::{validate_profile_id_from_auth_layer, GetProfileId},
};
use crate::{
    consts,
    routes::SessionState,
    services::ApplicationResponse,
    types::{api, domain},
};

/// Files stored without a profile remain accessible across the merchant.
fn validate_file_profile<T: GetProfileId + std::fmt::Debug>(
    profile_id: Option<common_utils::id_type::ProfileId>,
    file: &T,
) -> RouterResult<()> {
    match file.get_profile_id() {
        Some(_) => validate_profile_id_from_auth_layer(profile_id, file),
        None => Ok(()),
    }
}

pub async fn files_create_core(
    state: SessionState,
    platform: domain::Platform,
    profile_id: Option<common_utils::id_type::ProfileId>,
    create_file_request: api::CreateFileRequest,
) -> RouterResponse<files::CreateFileResponse> {
    helpers::validate_file_upload(
        &state,
        platform.get_processor().clone(),
        profile_id,
        create_file_request.clone(),
    )
    .await?;
    let file_id = common_utils::generate_id(consts::ID_LENGTH, "file");
    let file_key = format!(
        "{}/{}",
        platform
            .get_processor()
            .get_account()
            .get_id()
            .get_string_repr(),
        file_id
    );
    let file_new: diesel_models::FileMetadataNew = diesel_models::file::FileMetadataNew {
        file_id: file_id.clone(),
        merchant_id: platform.get_provider().get_account().get_id().clone(),
        file_name: create_file_request.file_name.clone(),
        file_size: create_file_request.file_size,
        file_type: create_file_request.file_type.to_string(),
        provider_file_id: None,
        file_upload_provider: None,
        available: false,
        connector_label: None,
        profile_id: None,
        merchant_connector_id: None,
        processor_merchant_id: Some(platform.get_processor().get_account().get_id().clone()),
        created_by: platform
            .get_initiator()
            .and_then(|initiator| initiator.to_created_by())
            .map(|created_by| created_by.to_string()),
    };

    let file_metadata_object = state
        .store
        .insert_file_metadata(file_new)
        .await
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Unable to insert file_metadata")?;
    let (provider_file_id, file_upload_provider, profile_id, merchant_connector_id) = Box::pin(
        helpers::upload_and_get_provider_provider_file_id_profile_id(
            &state,
            platform.get_processor(),
            &create_file_request,
            file_key.clone(),
        ),
    )
    .await?;

    // Update file metadata
    let update_file_metadata = diesel_models::file::FileMetadataUpdate::Update {
        provider_file_id: Some(provider_file_id),
        file_upload_provider: Some(file_upload_provider),
        available: true,
        profile_id,
        merchant_connector_id,
    };
    state
        .store
        .as_ref()
        .update_file_metadata(file_metadata_object, update_file_metadata)
        .await
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable_lazy(|| {
            format!("Unable to update file_metadata with file_id: {file_id}")
        })?;
    Ok(ApplicationResponse::Json(files::CreateFileResponse {
        file_id,
    }))
}

pub async fn files_delete_core(
    state: SessionState,
    processor: domain::Processor,
    profile_id: Option<common_utils::id_type::ProfileId>,
    req: api::FileId,
) -> RouterResponse<serde_json::Value> {
    let file_metadata_object = state
        .store
        .as_ref()
        .find_file_metadata_by_processor_merchant_id_file_id(
            processor.get_account().get_id(),
            &req.file_id,
        )
        .await
        .change_context(errors::ApiErrorResponse::FileNotFound)
        .attach_printable("Unable to retrieve file_metadata")?;
    validate_file_profile(profile_id, &file_metadata_object)?;
    helpers::delete_file_using_file_id(&state, req.file_id.clone(), &processor).await?;
    state
        .store
        .as_ref()
        .delete_file_metadata_by_processor_merchant_id_file_id(
            processor.get_account().get_id(),
            &req.file_id,
        )
        .await
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Unable to delete file_metadata")?;
    Ok(ApplicationResponse::StatusOk)
}

pub async fn files_retrieve_core(
    state: SessionState,
    processor: domain::Processor,
    profile_id: Option<common_utils::id_type::ProfileId>,
    req: api::FileRetrieveRequest,
) -> RouterResponse<serde_json::Value> {
    let file_metadata_object = state
        .store
        .as_ref()
        .find_file_metadata_by_processor_merchant_id_file_id(
            processor.get_account().get_id(),
            &req.file_id,
        )
        .await
        .change_context(errors::ApiErrorResponse::FileNotFound)
        .attach_printable("Unable to retrieve file_metadata")?;
    validate_file_profile(profile_id, &file_metadata_object)?;
    let file_info = helpers::retrieve_file_and_provider_file_id_from_file_id(
        &state,
        Some(req.file_id),
        req.dispute_id,
        &processor,
        api::FileDataRequired::Required,
    )
    .await?;
    let content_type = file_metadata_object
        .file_type
        .parse::<mime::Mime>()
        .change_context(errors::ApiErrorResponse::InternalServerError)
        .attach_printable("Failed to parse file content type")?;
    Ok(ApplicationResponse::FileData((
        file_info
            .file_data
            .ok_or(errors::ApiErrorResponse::FileNotAvailable)
            .attach_printable("File data not found")?,
        content_type,
    )))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use std::str::FromStr;

    use common_utils::id_type::ProfileId;

    use super::{validate_file_profile, GetProfileId};

    #[derive(Debug)]
    struct File(Option<ProfileId>);

    impl GetProfileId for File {
        fn get_profile_id(&self) -> Option<&ProfileId> {
            self.0.as_ref()
        }
    }

    fn profile(id: &str) -> ProfileId {
        ProfileId::from_str(id).unwrap()
    }

    #[test]
    fn allows_file_of_the_same_profile() {
        let file = File(Some(profile("pro_a")));
        assert!(validate_file_profile(Some(profile("pro_a")), &file).is_ok());
    }

    #[test]
    fn rejects_file_of_another_profile() {
        let file = File(Some(profile("pro_b")));
        assert!(validate_file_profile(Some(profile("pro_a")), &file).is_err());
    }

    #[test]
    fn allows_file_without_profile() {
        assert!(validate_file_profile(Some(profile("pro_a")), &File(None)).is_ok());
    }
}
