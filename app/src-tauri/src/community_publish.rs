//! The desktop Community form uses the native Account session.
use reqwest::{header, Client, RequestBuilder};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{sync::Mutex, time::Duration};
use tauri::State;
use trm_app_protocol::{ApiError, ApiResult};

use crate::{community_account, community_catalog, root_clone, AppState};

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum PublicationRequest {
    Resolve {
        url: String,
        revision: Option<String>,
    },
    Cover {
        bytes: Vec<u8>,
    },
    Submit {
        body: Value,
        key: String,
    },
    Batch {
        #[serde(rename = "batchId")]
        batch_id: String,
        items: Vec<Value>,
    },
    Author {
        id: String,
        page: Option<u32>,
        cursor: Option<String>,
        query: Option<String>,
        limit: Option<u32>,
    },
    Owned {
        page: Option<u32>,
        cursor: Option<String>,
        query: Option<String>,
        limit: Option<u32>,
    },
    Asset {
        id: String,
    },
    Version {
        id: String,
        #[serde(rename = "versionId")]
        version_id: String,
    },
    CoverPreview {
        id: String,
    },
    Categories {
        parent: Option<String>,
    },
    Mine {
        state: Option<String>,
        page: Option<u32>,
        limit: Option<u32>,
        batch: Option<String>,
    },
    Overview {
        limit: Option<u32>,
        batch: Option<String>,
    },
    Withdraw {
        id: String,
    },
}

fn unavailable(error: impl std::error::Error) -> ApiError {
    ApiError::new("unavailable", crate::diagnostics::error_chain(&error))
}

fn catalog_query(
    url: &mut url::Url,
    page: Option<u32>,
    cursor: Option<String>,
    query: Option<String>,
    limit: Option<u32>,
) {
    let mut pairs = url.query_pairs_mut();
    pairs.append_pair("productId", community_catalog::PRODUCT_ID);
    if let Some(page) = page {
        pairs.append_pair("page", &page.to_string());
    } else if let Some(cursor) = cursor {
        pairs.append_pair("cursor", &cursor);
    }
    if let Some(query) = query {
        pairs.append_pair("q", &query);
    }
    if let Some(limit) = limit {
        pairs.append_pair("limit", &limit.to_string());
    }
}

fn attach_cover(value: &mut Value, base: &url::Url) {
    if let (Some(id), Some(cover)) = (value["id"].as_str(), value["coverUploadId"].as_str()) {
        let mut url = community_catalog::endpoint(base, &["assets", id, "cover"]);
        url.query_pairs_mut().append_pair("v", cover);
        value["coverUrl"] = json!(url.as_str());
    }
}

fn overview_url(base: &reqwest::Url, limit: Option<u32>, batch: Option<String>) -> reqwest::Url {
    let mut url = community_catalog::endpoint(base, &["me", "submissions", "overview"]);
    url.query_pairs_mut()
        .append_pair("family", community_catalog::FAMILY);
    if let Some(limit) = limit {
        url.query_pairs_mut()
            .append_pair("limit", &limit.to_string());
    }
    if let Some(batch) = batch {
        url.query_pairs_mut().append_pair("batch", &batch);
    }
    url
}

fn attach_list_covers(value: &mut Value, base: &reqwest::Url) {
    if let Some(items) = value.get_mut("items").and_then(Value::as_array_mut) {
        for item in items {
            if item.get("asset").is_none() {
                attach_cover(item, base);
            } else if item["state"] == "published" {
                if let (Some(id), Some(cover)) =
                    (item["assetId"].as_str(), item["coverUploadId"].as_str())
                {
                    let mut url = community_catalog::endpoint(base, &["assets", id, "cover"]);
                    url.query_pairs_mut().append_pair("v", cover);
                    item["coverUrl"] = json!(url.as_str());
                }
            }
        }
    }
}

fn json_body(request: RequestBuilder, body: &Value) -> RequestBuilder {
    request
        .header(header::CONTENT_TYPE, "application/json")
        .body(body.to_string())
}

const MAX_COVER_UPLOAD_BYTES: usize = 1024 * 1024;

fn cover_body(request: RequestBuilder, bytes: &[u8]) -> ApiResult<RequestBuilder> {
    if bytes.len() > MAX_COVER_UPLOAD_BYTES || !bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        return Err(ApiError::new("invalid_cover", "Choose a JPEG cover."));
    }
    let boundary = format!("Fabric{:x}", Sha256::digest(bytes));
    let mut body = format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"purpose\"\r\n\r\npreview\r\n\
         --{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"cover.jpg\"\r\n\
         Content-Type: image/jpeg\r\n\r\n"
    )
    .into_bytes();
    body.extend_from_slice(bytes);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    Ok(request
        .header(
            header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={boundary}"),
        )
        .body(body))
}

#[tauri::command]
pub async fn community_publication(
    state: State<'_, Mutex<AppState>>,
    request: PublicationRequest,
) -> Result<serde_json::Value, crate::diagnostics::CommandError> {
    publication(&state, request)
        .await
        .map_err(|error| crate::diagnostics::CommandError::api("community_publication", error))
}

async fn publication(state: &State<'_, Mutex<AppState>>, request: PublicationRequest) -> ApiResult {
    let root = root_clone(state).map_err(ApiError::invalid)?;
    let base = community_catalog::publication_base(&root)?;
    let client = Client::builder()
        .timeout(Duration::from_secs(45))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(unavailable)?;
    let public = is_public(&request);
    let preview = matches!(&request, PublicationRequest::CoverPreview { .. });
    let mut builder = publication_request(&client, &base, request)?;
    if !public {
        builder = builder.bearer_auth(community_account::access_token().await?);
    }
    let response = builder
        .send()
        .await
        .map_err(|error| unavailable(error.without_url()))?;
    let status = response.status();
    if preview && status.is_success() {
        return cover_preview(response).await;
    }
    let body = response.text().await.map_err(unavailable)?;
    let mut value: Value = serde_json::from_str(&body).map_err(unavailable)?;
    if !status.is_success() {
        return Err(community_failure(&value, status));
    }
    attach_list_covers(&mut value, &base);
    if let Some(states) = value.get_mut("states").and_then(Value::as_object_mut) {
        for page in states.values_mut() {
            attach_list_covers(page, &base);
        }
    }
    if let Some(asset) = value.get_mut("asset") {
        attach_cover(asset, &base);
    }
    Ok(value)
}

/// Public catalog reads are sent without the account token.
fn is_public(request: &PublicationRequest) -> bool {
    matches!(
        request,
        PublicationRequest::Author { .. }
            | PublicationRequest::Asset { .. }
            | PublicationRequest::Version { .. }
            | PublicationRequest::Categories { .. }
    )
}

fn is_character_package(body: &Value) -> bool {
    body["asset"]["kind"] == "model"
        && body["asset"]["metadata"]["family"] == community_catalog::FAMILY
}

fn publication_request(
    client: &Client,
    base: &reqwest::Url,
    request: PublicationRequest,
) -> Result<reqwest::RequestBuilder, ApiError> {
    let endpoint = |path: &[&str]| community_catalog::endpoint(base, path);
    let builder = match request {
        PublicationRequest::Resolve { url, revision } => json_body(
            client.post(endpoint(&["sources", "resolve"])),
            &json!({ "url": url, "revision": revision }),
        ),
        PublicationRequest::Cover { bytes } => {
            cover_body(client.post(endpoint(&["uploads"])), &bytes)?
        }
        PublicationRequest::Submit { body, key } => {
            if !is_character_package(&body) {
                return Err(ApiError::invalid("Choose a GPT-SoVITS character package."));
            }
            let submit = client
                .post(endpoint(&["submissions"]))
                .header("Idempotency-Key", key);
            json_body(submit, &body)
        }
        PublicationRequest::Batch { batch_id, items } => {
            if !items.iter().all(|item| is_character_package(&item["body"])) {
                return Err(ApiError::invalid("Choose a character package."));
            }
            json_body(
                client.post(endpoint(&["submissions", "batch"])),
                &json!({ "batchId": batch_id, "items": items }),
            )
        }
        PublicationRequest::Author {
            id,
            page,
            cursor,
            query,
            limit,
        } => {
            let mut url = endpoint(&["authors", &id]);
            catalog_query(&mut url, page, cursor, query, limit);
            client.get(url)
        }
        PublicationRequest::Owned {
            page,
            cursor,
            query,
            limit,
        } => {
            let mut url = endpoint(&["me", "assets"]);
            catalog_query(&mut url, page, cursor, query, limit);
            client.get(url)
        }
        PublicationRequest::Asset { id } => client.get(endpoint(&["assets", &id])),
        PublicationRequest::Version { id, version_id } => {
            client.get(endpoint(&["assets", &id, "versions", &version_id]))
        }
        PublicationRequest::CoverPreview { id } => {
            client.get(endpoint(&["uploads", &id, "content"]))
        }
        PublicationRequest::Categories { parent } => {
            let mut url = endpoint(&["categories"]);
            if let Some(parent) = parent {
                url.query_pairs_mut().append_pair("parent", &parent);
            }
            client.get(url)
        }
        PublicationRequest::Mine {
            state,
            page,
            limit,
            batch,
        } => client.get(submissions_url(
            endpoint(&["me", "submissions"]),
            state,
            page,
            limit,
            batch,
        )),
        PublicationRequest::Overview { limit, batch } => {
            client.get(overview_url(base, limit, batch))
        }
        PublicationRequest::Withdraw { id } => {
            client.post(endpoint(&["submissions", &id, "withdraw"]))
        }
    };
    Ok(builder)
}

/// The signed-in author's submissions for this product, optionally filtered.
fn submissions_url(
    mut url: reqwest::Url,
    state: Option<String>,
    page: Option<u32>,
    limit: Option<u32>,
    batch: Option<String>,
) -> reqwest::Url {
    let mut query = url.query_pairs_mut();
    query.append_pair("family", community_catalog::FAMILY);
    if let Some(state) = state {
        query.append_pair("state", &state);
    }
    if let Some(batch) = batch {
        query.append_pair("batch", &batch);
    }
    if let Some(page) = page {
        query.append_pair("page", &page.to_string());
    }
    if let Some(limit) = limit {
        query.append_pair("limit", &limit.to_string());
    }
    drop(query);
    url
}

const COVER_TYPES: [&str; 5] = [
    "image/jpeg",
    "image/png",
    "image/webp",
    "image/avif",
    "image/gif",
];
const MAX_COVER_BYTES: u64 = 8 * 1024 * 1024;

/// A private cover preview, returned as a data URL so the page needs no token.
async fn cover_preview(response: reqwest::Response) -> ApiResult {
    let mime = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    let too_large = response
        .content_length()
        .is_none_or(|size| size > MAX_COVER_BYTES);
    if !COVER_TYPES.contains(&mime.as_str()) || too_large {
        return Err(ApiError::invalid("Invalid Community cover."));
    }
    let bytes = response.bytes().await.map_err(unavailable)?;
    let url = format!(
        "data:{mime};base64,{}",
        crate::wallpaper::encode_base64(&bytes)
    );
    Ok(json!({ "url": url }))
}

fn community_failure(value: &Value, status: reqwest::StatusCode) -> ApiError {
    let error = &value["error"];
    let code = error["code"].as_str().unwrap_or("unavailable");
    let mut failure = ApiError::new(
        code,
        error["message"]
            .as_str()
            .unwrap_or("Community request failed."),
    );
    failure.details = json!({ "http_status": status.as_u16() });
    if let Some(seconds) = error["retryAfter"].as_u64() {
        failure.details["retryAfter"] = json!(seconds);
    }
    failure
}

#[cfg(test)]
mod overview_tests {
    use super::*;

    #[test]
    fn overview_action_preserves_family_limit_and_encoded_batch() {
        let request: PublicationRequest = serde_json::from_value(json!({
            "action": "overview", "limit": 16, "batch": "batch / & value"
        }))
        .unwrap();
        let PublicationRequest::Overview { limit, batch } = request else {
            panic!("Wrong action");
        };
        let base = reqwest::Url::parse("https://community.test/v1/community").unwrap();
        let url = overview_url(&base, limit, batch);
        assert_eq!(url.path(), "/v1/community/me/submissions/overview");
        let query: std::collections::HashMap<_, _> = url.query_pairs().into_owned().collect();
        assert_eq!(
            query.get("family").map(String::as_str),
            Some(community_catalog::FAMILY)
        );
        assert_eq!(query.get("limit").map(String::as_str), Some("16"));
        assert_eq!(
            query.get("batch").map(String::as_str),
            Some("batch / & value")
        );
        let default: PublicationRequest =
            serde_json::from_value(json!({ "action": "overview" })).unwrap();
        assert!(matches!(
            default,
            PublicationRequest::Overview {
                limit: None,
                batch: None
            }
        ));
    }

    #[test]
    fn overview_pages_keep_the_existing_published_cover_behavior() {
        let base = reqwest::Url::parse("https://community.test/v1/community").unwrap();
        let mut page = json!({ "items": [
            { "asset": {}, "assetId": "published-model", "state": "published", "coverUploadId": "cover-id" },
            { "asset": {}, "assetId": "pending-model", "state": "pending", "coverUploadId": "private-cover" }
        ], "page": 1, "totalPages": 1 });
        attach_list_covers(&mut page, &base);
        assert_eq!(
            page["items"][0]["coverUrl"],
            "https://community.test/v1/community/assets/published-model/cover?v=cover-id"
        );
        assert!(page["items"][1].get("coverUrl").is_none());
        assert_eq!(page["page"], 1);
        assert_eq!(page["totalPages"], 1);
    }

    #[test]
    fn cover_upload_body_enforces_one_mib_limit() {
        let client = Client::new();
        let mut exact = vec![0u8; MAX_COVER_UPLOAD_BYTES];
        exact[0..3].copy_from_slice(&[0xff, 0xd8, 0xff]);
        assert!(cover_body(client.post("https://community.test/v1/community/uploads"), &exact).is_ok());

        let mut too_large = vec![0u8; MAX_COVER_UPLOAD_BYTES + 1];
        too_large[0..3].copy_from_slice(&[0xff, 0xd8, 0xff]);
        let err = cover_body(
            client.post("https://community.test/v1/community/uploads"),
            &too_large,
        )
        .unwrap_err();
        assert_eq!(err.code, "invalid_cover");
    }
}
