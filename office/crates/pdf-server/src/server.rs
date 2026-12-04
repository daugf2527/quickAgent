use crate::{
    annotate::{self, Annotation},
    inspect, sample,
    transform::{self, PageOp},
    uploads::{self, Input, UploadStore},
};
use anyhow::{ensure, Result};
use axum::{
    body::{Body, Bytes},
    extract::{DefaultBodyLimit, Path, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post, put},
    Json, Router,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use lopdf::Document;
use serde::Deserialize;
use serde_json::json;
use std::{
    env,
    io::{self, BufReader, BufWriter, Seek, Write},
    net::{IpAddr, SocketAddr},
    sync::Arc,
};
use tokio::{io::AsyncReadExt, sync::Semaphore};

const JSON_LIMIT: usize = 128 * 1024 * 1024;

pub fn bind_address(bind: Option<&str>, port: Option<&str>) -> Result<SocketAddr> {
    let bind = bind.unwrap_or("127.0.0.1");
    if let Ok(addr) = bind.parse::<SocketAddr>() {
        return Ok(addr);
    }
    Ok(SocketAddr::new(
        bind.parse::<IpAddr>()?,
        port.unwrap_or("8082").parse()?,
    ))
}

pub async fn serve() -> Result<()> {
    let addr = bind_address(
        env::var("BIND").ok().as_deref(),
        env::var("PORT").ok().as_deref(),
    )?;
    let app = router_with_tempdir(tempfile::tempdir()?);
    let listener = tokio::net::TcpListener::bind(addr).await?;
    eprintln!("PDF Studio API: http://{}", listener.local_addr()?);
    axum::serve(listener, app).await?;
    Ok(())
}

#[derive(Clone)]
struct App {
    uploads: Arc<UploadStore>,
    editing: Arc<Semaphore>,
    downloads: Arc<Semaphore>,
}

pub fn router() -> Router {
    router_with_tempdir(tempfile::tempdir().expect("create PDF temporary storage"))
}

pub fn router_with_tempdir(root: tempfile::TempDir) -> Router {
    Router::new()
        .route(
            "/api/health",
            get(|| async { Json(json!({"ok":true,"version":1})) }),
        )
        .route(
            "/api/pdf/sample",
            get(|| async { blocking(|| Ok(sample_response(sample::generate()?))).await }),
        )
        .route("/api/pdf/uploads", post(create))
        .route("/api/pdf/uploads/{id}", put(append).delete(delete))
        .route("/api/pdf/inspect", post(inspect_pdf))
        .route("/api/pdf/export", post(export_pdf))
        .route("/api/pdf/merge", post(merge_pdf))
        .route("/api/pdf/split", post(split_pdf))
        .layer(DefaultBodyLimit::max(JSON_LIMIT))
        .with_state(App {
            uploads: Arc::new(UploadStore::new(root)),
            editing: Arc::new(Semaphore::new(1)),
            downloads: Arc::new(Semaphore::new(4)),
        })
}

struct ApiError(StatusCode, String, Option<String>);
impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let body = match self.2 {
            Some(id) => json!({"error":self.1,"docId":id}),
            None => json!({"error":self.1}),
        };
        (self.0, Json(body)).into_response()
    }
}
impl From<uploads::Failure> for ApiError {
    fn from((status, message): uploads::Failure) -> Self {
        Self(status, message.into(), None)
    }
}
fn invalid(message: impl Into<String>) -> ApiError {
    ApiError(StatusCode::BAD_REQUEST, message.into(), None)
}
fn internal() -> ApiError {
    ApiError(
        StatusCode::INTERNAL_SERVER_ERROR,
        "PDF operation failed".into(),
        None,
    )
}

async fn create(State(app): State<App>) -> Result<impl IntoResponse, ApiError> {
    Ok((
        StatusCode::CREATED,
        Json(json!({"docId":app.uploads.create().await?})),
    ))
}
async fn append(
    State(app): State<App>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Body,
) -> Result<impl IntoResponse, ApiError> {
    let offset = headers
        .get("x-chunk-offset")
        .and_then(|h| h.to_str().ok())
        .and_then(|h| h.parse().ok())
        .ok_or_else(|| invalid("expected numeric X-Chunk-Offset"))?;
    if headers
        .get(header::CONTENT_LENGTH)
        .and_then(|h| h.to_str().ok())
        .and_then(|h| h.parse::<u64>().ok())
        .is_some_and(|size| size > uploads::CHUNK_LIMIT)
    {
        return Err((StatusCode::PAYLOAD_TOO_LARGE, "PDF chunk exceeds 16 MiB").into());
    }
    // A disconnected client must not cancel the rollback of an incomplete chunk.
    let (id, size) = tokio::spawn(async move {
        let size = app.uploads.append(&id, offset, body).await?;
        Ok::<_, uploads::Failure>((id, size))
    })
    .await
    .map_err(|_| internal())??;
    Ok(Json(json!({"docId":id,"size":size})))
}
async fn delete(State(app): State<App>, Path(id): Path<String>) -> Result<StatusCode, ApiError> {
    tokio::spawn(async move { app.uploads.delete(&id).await })
        .await
        .map_err(|_| internal())??;
    Ok(StatusCode::NO_CONTENT)
}

async fn blocking(f: impl FnOnce() -> Result<Response> + Send + 'static) -> Response {
    match tokio::task::spawn_blocking(f).await {
        Ok(Ok(response)) => response,
        Ok(Err(err)) => invalid(err.to_string()).into_response(),
        Err(_) => internal().into_response(),
    }
}
fn sample_response(bytes: Vec<u8>) -> Response {
    (
        [
            (header::CONTENT_TYPE, "application/pdf"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        bytes,
    )
        .into_response()
}

async fn output(app: App, f: impl FnOnce() -> Result<Document> + Send + 'static) -> Response {
    let Ok(download) = app.downloads.clone().acquire_owned().await else {
        return internal().into_response();
    };
    let Ok(editing) = app.editing.clone().acquire_owned().await else {
        return internal().into_response();
    };
    blocking(move || {
        let _editing = editing;
        let mut file = tempfile::tempfile_in(app.uploads.path())?;
        {
            let mut writer = BufWriter::new(&mut file);
            crate::save_to_writer(f()?, &mut writer)?;
            writer.flush()?;
        }
        let size = file.metadata()?.len();
        file.rewind()?;
        // The unlinked file and its slot live only as long as the response body.
        let stream = futures_util::stream::try_unfold(
            (tokio::fs::File::from_std(file), download),
            |(mut file, slot)| async move {
                let mut bytes = Vec::with_capacity(64 * 1024);
                if file.read_buf(&mut bytes).await? == 0 {
                    return Ok::<_, io::Error>(None);
                }
                Ok(Some((Bytes::from(bytes), (file, slot))))
            },
        );
        Ok((
            [
                (header::CONTENT_TYPE, "application/pdf".to_owned()),
                (header::CACHE_CONTROL, "no-store".into()),
                (header::CONTENT_LENGTH, size.to_string()),
            ],
            Body::from_stream(stream),
        )
            .into_response())
    })
    .await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DocId {
    doc_id: String,
}

async fn inspect_pdf(
    State(app): State<App>,
    headers: HeaderMap,
    body: Body,
) -> Result<Response, ApiError> {
    let is_json = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.split(';').next() == Some("application/json"));
    let editing = app
        .editing
        .clone()
        .acquire_owned()
        .await
        .map_err(|_| internal())?;
    if is_json {
        let body = axum::body::to_bytes(body, 4096)
            .await
            .map_err(|_| invalid("invalid inspect request body"))?;
        let req: DocId = serde_json::from_slice(&body).map_err(|err| invalid(err.to_string()))?;
        let input = lookup(&app, &req.doc_id).await?;
        Ok(blocking(move || {
            let _editing = editing;
            inspected(open(input)?)
        })
        .await)
    } else {
        let (mut file, size) = uploads::spool(body, app.uploads.path()).await?;
        Ok(blocking(move || {
            let _editing = editing;
            file.rewind()?;
            inspected(crate::load_reader(BufReader::new(file), size)?)
        })
        .await)
    }
}
fn inspected(doc: Document) -> Result<Response> {
    Ok(Json(inspect::inspect(&doc)).into_response())
}

async fn lookup(app: &App, id: &str) -> Result<Input, ApiError> {
    app.uploads.open(id).await.map_err(|err| {
        let mut error = ApiError::from(err);
        if err == uploads::MISSING {
            error.2 = Some(id.to_owned());
        }
        error
    })
}
fn open(input: Input) -> Result<Document> {
    crate::load_reader(BufReader::new(&input.file), input.size)
}
fn decode(encoded: String) -> Result<Document> {
    ensure!(
        encoded.len() as u64 <= crate::max_pdf_bytes().div_ceil(3) * 4,
        "PDF exceeds PDF_MAX_BYTES"
    );
    crate::load(&STANDARD.decode(encoded)?)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Draft {
    doc_id: Option<String>,
    pdf_base64: Option<String>,
    page_ops: Option<Vec<PageOp>>,
    #[serde(default)]
    annotations: Vec<Annotation>,
}
struct ReadyDraft {
    input: PdfInput,
    page_ops: Option<Vec<PageOp>>,
    annotations: Vec<Annotation>,
}
enum PdfInput {
    Uploaded(Input),
    Legacy(String),
}
impl PdfInput {
    fn load(self) -> Result<Document> {
        match self {
            Self::Uploaded(input) => open(input),
            Self::Legacy(base64) => decode(base64),
        }
    }
}
impl Draft {
    async fn prepare(self, app: &App) -> Result<ReadyDraft, ApiError> {
        let input = if let Some(id) = self.doc_id {
            PdfInput::Uploaded(lookup(app, &id).await?)
        } else if let Some(data) = self.pdf_base64 {
            PdfInput::Legacy(data)
        } else {
            return Err(invalid("expected docId or pdfBase64"));
        };
        Ok(ReadyDraft {
            input,
            page_ops: self.page_ops,
            annotations: self.annotations,
        })
    }
}
impl ReadyDraft {
    fn load(self) -> Result<Document> {
        let mut doc = self.input.load()?;
        if let Some(ops) = self.page_ops {
            transform::modify(&mut doc, &ops)?;
        }
        annotate::add(&mut doc, &self.annotations)?;
        Ok(doc)
    }
}
async fn export_pdf(State(app): State<App>, Json(req): Json<Draft>) -> Result<Response, ApiError> {
    let draft = req.prepare(&app).await?;
    Ok(output(app, move || draft.load()).await)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Split {
    doc_id: Option<String>,
    pdf_base64: Option<String>,
    page_ops: Option<Vec<PageOp>>,
    #[serde(default)]
    annotations: Vec<Annotation>,
    ranges: String,
}
async fn split_pdf(State(app): State<App>, Json(req): Json<Split>) -> Result<Response, ApiError> {
    let draft = Draft {
        doc_id: req.doc_id,
        pdf_base64: req.pdf_base64,
        page_ops: req.page_ops,
        annotations: req.annotations,
    }
    .prepare(&app)
    .await?;
    Ok(output(app, move || {
        let mut doc = draft.load()?;
        transform::split(&mut doc, &req.ranges)?;
        Ok(doc)
    })
    .await)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Merge {
    primary: Option<Draft>,
    extra_doc_ids: Option<Vec<String>>,
    files_base64: Option<Vec<String>>,
}
async fn merge_pdf(State(app): State<App>, Json(req): Json<Merge>) -> Result<Response, ApiError> {
    if let Some(primary) = req.primary {
        let ids = req.extra_doc_ids.unwrap_or_default();
        if !(1..20).contains(&ids.len()) || primary.doc_id.is_none() {
            return Err(invalid("merge requires primary docId and 1–19 extra PDFs"));
        }
        let primary = primary.prepare(&app).await?;
        let mut size = match &primary.input {
            PdfInput::Uploaded(input) => input.size,
            PdfInput::Legacy(_) => 0,
        };
        let mut extras = Vec::new();
        for id in ids {
            let input = lookup(&app, &id).await?;
            size += input.size;
            if size > 2 * crate::max_pdf_bytes() {
                return Err(invalid("merge inputs exceed twice PDF_MAX_BYTES"));
            }
            extras.push(input);
        }
        Ok(output(app, move || {
            let mut docs = vec![primary.load()?];
            for input in extras {
                docs.push(open(input)?);
            }
            transform::merge(docs)
        })
        .await)
    } else {
        let files = req.files_base64.unwrap_or_default();
        if !(2..=20).contains(&files.len()) {
            return Err(invalid("merge requires 2–20 PDFs"));
        }
        Ok(output(app, move || {
            transform::merge(files.into_iter().map(decode).collect::<Result<_>>()?)
        })
        .await)
    }
}
