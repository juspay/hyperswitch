/// Blocklist - Count Entries
///
/// Counts entries for the required `data_kind`, such as `generic_card_bin`.
#[utoipa::path(
    get,
    path = "/blocklist/count",
    params (
        ("data_kind" = BlocklistDataKind, Query, description = "Kind of blocklist entries to count"),
        ("transaction_type" = Option<BlocklistTransactionType>, Query, description = "Counts only payment or payout when selected. When omitted, counts both, including legacy NULL entries. Legacy NULL entries belong to payment when filtered."),
        ("X-Profile-Id" = Option<String>, Header, description = "Restricts the count to entries \
         belonging to this business profile, plus entries with no profile. If omitted, the \
         merchant's default profile is used; merchants with more than one profile have no default \
         and will receive an error asking for this header."),
         (
             "X-Connected-Merchant-Id" = Option<String>, Header,
             description = "Merchant ID of the connected merchant on whose behalf the operation is performed. \
            Required when authenticating with a platform merchant's API key. \
            Standard and connected merchants must not send it.",
             example = "merchant_abc"
         )
    ),
    responses(
        (status = 200, description = "Blocklist entry counts", body = BlocklistCountResponse),
        (status = 400, description = "Invalid Data, or no profile could be resolved")
    ),
    tag = "Blocklist",
    operation_id = "Count blocked fingerprints of a particular kind",
    security(("api_key" = []), ("jwt_key" = []))
)]
pub async fn get_blocklist_count() {}

/// Blocklist - Look Up a Value
///
/// Use `GET /blocklist/lookup?data=424242` to check whether a BIN or fingerprint is on the blocklist. Read `blocked` and `transaction_types` in the response.
/// This matches only the exact stored value. To check whether a card would be blocked, use `POST /payments/{payment_id}/eligibility`.
#[utoipa::path(
    get,
    path = "/blocklist/lookup",
    params (
        ("data" = String, Query, description = "The raw value to check against the blocklist, e.g. a card BIN"),
        ("transaction_type" = Option<BlocklistTransactionType>, Query, description = "Looks up only payment or payout when selected. When omitted, both are included. Legacy NULL transaction namespaces belong to payment."),
        ("X-Profile-Id" = Option<String>, Header, description = "Restricts the lookup to entries \
         belonging to this business profile, plus entries with no profile. If omitted, the \
         merchant's default profile is used; merchants with more than one profile have no default \
         and will receive an error asking for this header."),
         (
             "X-Connected-Merchant-Id" = Option<String>, Header,
             description = "Merchant ID of the connected merchant on whose behalf the operation is performed. \
            Required when authenticating with a platform merchant's API key. \
            Standard and connected merchants must not send it.",
             example = "merchant_abc"
         )
    ),
    responses(
        (status = 200, description = "All matches within the resolved profile, including merchant-wide entries. transaction_types contains distinct matching payment/payout namespaces, without data kinds or profile IDs.", body = BlocklistLookupResponse,
            examples(
                ("Blocked for payments" = (value = json!({"data": "424242", "blocked": true, "transaction_types": ["payment"]}))),
                ("No matching entry" = (value = json!({"data": "411111", "blocked": false, "transaction_types": []})))
            )
        ),
        (status = 400, description = "Invalid Data, or no profile could be resolved")
    ),
    tag = "Blocklist",
    operation_id = "Look up whether a value is blocked",
    security(("api_key" = []), ("jwt_key" = []))
)]
pub async fn lookup_blocklist_entry() {}

/// Blocklist - Toggle the Payment Guard
///
/// Send `POST /blocklist/toggle?status=true` to enable the merchant's payment blocklist guard or `status=false` to disable it.
/// The response returns the value this call stored.
/// If your deployment uses Superposition, its value for `payments.payment_blocklist_guard` takes precedence over this setting.
#[utoipa::path(
    post,
    path = "/blocklist/toggle",
    params (
        ("status" = bool, Query, description = "Boolean value to enable/disable blocklist"),
        (
            "X-Connected-Merchant-Id" = Option<String>, Header,
            description = "Merchant ID of the connected merchant on whose behalf the operation is performed. \
            Required when authenticating with a platform merchant's API key. \
            Standard and connected merchants must not send it.",
            example = "merchant_abc"
        )
    ),
    responses(
        (status = 200, description = "Blocklist guard enabled/disabled", body = ToggleBlocklistResponse,
            example = json!({"blocklist_guard_status": "enabled"})
        ),
        (status = 400, description = "Invalid Data")
    ),
    tag = "Blocklist",
    operation_id = "Toggle blocklist guard for a particular merchant",
    security(("api_key" = []), ("jwt_key" = []))
)]
pub async fn toggle_blocklist_guard() {}

/// Blocklist - Add an Entry
///
/// Block a card fingerprint or BIN. For a BIN, send `generic_card_bin` with 6 to 10 digits.
/// For a fingerprint, send the `fingerprint` from a payment response. A raw card number doesn't match.
/// The response returns the submitted value in `fingerprint_id`, even for a BIN.
/// To enforce payment blocks, enable the guard with `POST /blocklist/toggle?status=true`. Blocked cards are rejected at `POST /payments/{payment_id}/confirm`.
/// If your deployment uses Superposition, its value for `payments.payment_blocklist_guard` takes precedence over the toggle.
#[utoipa::path(
    post,
    path = "/blocklist",
    request_body(
        content = BlocklistEntryRequest,
        example = json!({"type": "generic_card_bin", "data": "424242"})
    ),
    params (
        ("X-Profile-Id" = Option<String>, Header, description = "The business profile to block this \
         entry under. Ignored when authenticating with a JWT, which carries its own profile. If \
         omitted, the merchant's default profile is used; merchants with more than one profile have \
         no default and will receive an error asking for this header."),
         (
             "X-Connected-Merchant-Id" = Option<String>, Header,
             description = "Merchant ID of the connected merchant on whose behalf the operation is performed. \
            Required when authenticating with a platform merchant's API key. \
            Standard and connected merchants must not send it.",
             example = "merchant_abc"
         )
    ),
    responses(
        (status = 200, description = "Fingerprint Blocked", body = BlocklistResponse),
        (status = 400, description = "Invalid Data, or no profile could be resolved")
    ),
    tag = "Blocklist",
    operation_id = "Block a Fingerprint",
    security(("api_key" = []), ("jwt_key" = []))
)]
pub async fn add_entry_to_blocklist() {}

/// Blocklist - Remove an Entry
///
/// Remove a fingerprint or BIN by sending the entry's `type` and `data`. Use the same `transaction_type` as when you added it.
#[utoipa::path(
    delete,
    path = "/blocklist",
    request_body(
        content = BlocklistEntryRequest,
        example = json!({"type": "generic_card_bin", "data": "424242"})
    ),
    params (
        ("X-Profile-Id" = Option<String>, Header, description = "The business profile to unblock \
         this entry from. Only entries belonging to that profile, or entries with no profile, are \
         removed - an entry blocked under a different profile is not affected and the request \
         returns 404. Resolution follows the same rules as blocking."),
         (
             "X-Connected-Merchant-Id" = Option<String>, Header,
             description = "Merchant ID of the connected merchant on whose behalf the operation is performed. \
            Required when authenticating with a platform merchant's API key. \
            Standard and connected merchants must not send it.",
             example = "merchant_abc"
         )
    ),
    responses(
        (status = 200, description = "Fingerprint Unblocked", body = BlocklistResponse),
        (status = 400, description = "Invalid Data, or no profile could be resolved"),
        (status = 404, description = "No entry for this fingerprint under the resolved profile")
    ),
    tag = "Blocklist",
    operation_id = "Unblock a Fingerprint",
    security(("api_key" = []), ("jwt_key" = []))
)]
pub async fn remove_entry_from_blocklist() {}

/// Blocklist - List Entries
///
/// The `data_kind` query parameter is required. For BIN entries, use `GET /blocklist?data_kind=generic_card_bin`.
/// To check a single value, use `GET /blocklist/lookup?data=424242`.
#[utoipa::path(
    get,
    path = "/blocklist",
    params (
        ("data_kind" = BlocklistDataKind, Query, description = "Kind of entry to list, e.g. `generic_card_bin`."),
        ("transaction_type" = Option<BlocklistTransactionType>, Query, description = "Blocklist flow: payment (default) or payout."),
        ("limit" = Option<u16>, Query, description = "Maximum entries to return. Defaults to 10."),
        ("offset" = Option<u16>, Query, description = "Number of entries to skip. Defaults to 0."),
        ("X-Profile-Id" = Option<String>, Header, description = "Restricts the listing to entries \
         belonging to this business profile, plus entries with no profile. Ignored when \
         authenticating with a JWT, which carries its own profile. If no profile is resolved \
         for an API key, all of the merchant's entries are returned."),
         (
             "X-Connected-Merchant-Id" = Option<String>, Header,
             description = "Merchant ID of the connected merchant on whose behalf the operation is performed. \
            Required when authenticating with a platform merchant's API key. \
            Standard and connected merchants must not send it.",
             example = "merchant_abc"
         )
    ),
    responses(
        (status = 200, description = "Blocked entries and counts", body = ListBlocklistResponse),
        (status = 400, description = "Invalid Data")
    ),
    tag = "Blocklist",
    operation_id = "List Blocked fingerprints of a particular kind",
    security(("api_key" = []), ("jwt_key" = []))
)]
pub async fn list_blocked_payment_methods() {}

/// Blocklist - Upload a Batch
///
/// Upload a CSV file of entries to add to the blocklist.
#[utoipa::path(
    post,
    path = "/blocklist/batch",
    request_body(
        content = String,
        content_type = "multipart/form-data",
        description = "A multipart/form-data request with a `file` field containing a UTF-8 CSV (max 5 MiB). \
            The part's `filename` is recorded on the job and returned as `file_name`. \
            The CSV header is `type,data,metadata,transaction_type`; older headers without `transaction_type` are accepted. \
            `type`: one of `generic_card_bin` (6 to 10 digits), `card_bin` (6 digits), `extended_card_bin` (8 digits), `fingerprint`. \
            `metadata`: optional, `key=value` pairs separated by `;` (e.g. `reason=fraud;source=manual`). \
            `transaction_type`: optional, `payment` (default) or `payout`; selection may differ per row. \
            Invalid CSV transaction-type values are rejected even when a query override is selected. \
            Maximum 100,000 data rows.",
    ),
    params (
        ("transaction_type" = Option<BlocklistTransactionType>, Query, description = "Overrides every CSV row with payment or payout when selected. When omitted, row selections are used; missing or empty row values default to payment."),
        ("X-Profile-Id" = Option<String>, Header, description = "The business profile every entry \
         in this upload is blocked under. Resolution follows the same rules as blocking a single \
         entry."),
         (
             "X-Connected-Merchant-Id" = Option<String>, Header,
             description = "Merchant ID of the connected merchant on whose behalf the operation is performed. \
            Required when authenticating with a platform merchant's API key. \
            Standard and connected merchants must not send it.",
             example = "merchant_abc"
         )
    ),
    responses(
        (status = 202, description = "Batch blocklist job initiated", body = BatchBlocklistUploadResponse),
        (status = 400, description = "CSV validation error, file exceeds 5 MiB limit, or no profile could be resolved"),
    ),
    tag = "Blocklist",
    operation_id = "Upload a batch blocklist CSV",
    security(("api_key" = []), ("jwt_key" = []))
)]
pub async fn upload_batch_blocklist() {}

/// Blocklist - Retrieve a Job
///
/// Check the status of a blocklist job by ID.
#[utoipa::path(
    get,
    path = "/blocklist/batch/{job_id}",
    params(
        ("job_id" = String, Path, description = "The job ID returned by the batch upload endpoint, \
         or the export ID returned by `POST /blocklist/export`"),
         (
             "X-Connected-Merchant-Id" = Option<String>, Header,
             description = "Merchant ID of the connected merchant on whose behalf the operation is performed. \
            Required when authenticating with a platform merchant's API key. \
            Standard and connected merchants must not send it.",
             example = "merchant_abc"
         )
    ),
    responses(
        (status = 200, description = "Batch blocklist job status. For a completed export whose file \
         is still stored, this is where the short-lived `download_url` is issued.",
         body = BatchBlocklistJobStatusResponse),
        (status = 404, description = "Job not found"),
    ),
    tag = "Blocklist",
    operation_id = "Get batch blocklist job status",
    security(("api_key" = []), ("jwt_key" = []))
)]
pub async fn get_batch_blocklist_job_status() {}

/// Blocklist - List Jobs
///
/// List blocklist jobs for the merchant.
#[utoipa::path(
    get,
    path = "/blocklist/batch",
    params(
        ("limit" = Option<u8>, Query, description = "Maximum number of jobs to return (default 10, max 100)"),
        ("offset" = Option<u32>, Query, description = "Zero-based offset for pagination (default 0)"),
        ("job_type" = Option<BatchBlocklistJobType>, Query, description = "Restricts the listing to \
         `upload`, `export`, or `profile_clone` jobs. All kinds are returned when omitted, newest first."),
        ("X-Profile-Id" = Option<String>, Header, description = "Restricts the listing to jobs run \
         for this business profile, plus jobs that predate profile scoping. When no profile can be \
         resolved, all of the merchant's jobs are returned, as before."),
         (
             "X-Connected-Merchant-Id" = Option<String>, Header,
             description = "Merchant ID of the connected merchant on whose behalf the operation is performed. \
            Required when authenticating with a platform merchant's API key. \
            Standard and connected merchants must not send it.",
             example = "merchant_abc"
         )
    ),
    responses(
        (status = 200, description = "List of batch blocklist jobs. Rows report `downloadable`, but \
         never `download_url` - fetch the link from `GET /blocklist/batch/{job_id}` when the \
         merchant asks for that specific file.", body = ListBatchBlocklistJobsResponse),
    ),
    tag = "Blocklist",
    operation_id = "List batch blocklist jobs",
    security(("api_key" = []), ("jwt_key" = []))
)]
pub async fn list_batch_blocklist_jobs() {}

/// Blocklist - Export Entries
///
/// Start a CSV export of blocklist entries for a profile.
#[utoipa::path(
    post,
    path = "/blocklist/export",
    params (
        ("transaction_type" = Option<BlocklistTransactionType>, Query, description = "Exports only \
         `payment` or `payout` entries when selected. Both are exported when omitted."),
        ("X-Profile-Id" = Option<String>, Header, description = "The business profile whose \
         blocklist is exported. Resolution follows the same rules as blocking a single entry."),
         (
             "X-Connected-Merchant-Id" = Option<String>, Header,
             description = "Merchant ID of the connected merchant on whose behalf the operation is performed. \
            Required when authenticating with a platform merchant's API key. \
            Standard and connected merchants must not send it.",
             example = "merchant_abc"
         )
    ),
    responses(
        (status = 202, description = "Blocklist export started", body = BlocklistExportResponse),
        (status = 400, description = "Invalid transaction type, or no profile could be resolved"),
    ),
    tag = "Blocklist",
    operation_id = "Start a blocklist CSV export",
    security(("api_key" = []), ("jwt_key" = []))
)]
pub async fn create_blocklist_export() {}

/// Blocklist - Clone Entries
///
/// Copies a business profile's blocklist entries onto other profiles of the same merchant. The
/// copy runs as one background job whose process tracker clones onto the targets one at a time.
/// Poll `/blocklist/batch/{job_id}` for per-target progress in the job metadata.
#[utoipa::path(
    post,
    path = "/blocklist/clone",
    request_body = CloneBlocklistEntriesRequest,
    params(
        ("X-Profile-Id" = Option<String>, Header, description = "Source profile whose entries are copied; it also owns the clone job. Required when the authenticated dashboard session does not provide a profile context")
    ),
    responses(
        (status = 200, description = "One background job was started; it clones onto the target profiles one at a time", body = CloneBlocklistEntriesResponse),
        (status = 400, description = "Missing profile context, no targets given, or a target is the source profile"),
        (status = 404, description = "The source or a target profile does not belong to the merchant"),
    ),
    tag = "Blocklist",
    operation_id = "Clone blocklist entries across profiles",
    security(("api_key" = []), ("jwt_key" = []))
)]
pub async fn clone_blocklist_entries() {}
