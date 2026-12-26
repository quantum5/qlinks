use std::{borrow::Cow, time::Duration};

use axum::{
    Router,
    extract::State,
    http::{HeaderValue, StatusCode, Uri, header},
    response::{IntoResponse, Response},
    routing::get,
};
use percent_encoding::{AsciiSet, CONTROLS, percent_decode_str, utf8_percent_encode};
use sqlx::MySqlPool;
use tokio::{sync::mpsc, time::timeout};

pub const POWERED_BY: &str = "QLinks <https://github.com/quantum5/qlinks>";

#[derive(Clone)]
struct Edge {
    pool: MySqlPool,
    powered_by: HeaderValue,
    alerts: Option<mpsc::Sender<String>>,
}

pub fn router(
    pool: MySqlPool,
    powered_by: HeaderValue,
    alerts: Option<mpsc::Sender<String>>,
) -> Router {
    Router::new().fallback(get(serve)).with_state(Edge {
        pool,
        powered_by,
        alerts,
    })
}

fn slug(uri: &Uri) -> Result<Cow<'_, str>, StatusCode> {
    let path = uri
        .path()
        .strip_prefix('/')
        .ok_or(StatusCode::BAD_REQUEST)?;
    percent_decode_str(path)
        .decode_utf8()
        .map_err(|_| StatusCode::BAD_REQUEST)
}

async fn serve(State(edge): State<Edge>, uri: Uri) -> Result<Response, StatusCode> {
    let path = slug(&uri)?;

    let reason = match timeout(Duration::from_secs(2), edge.resolve(&path)).await {
        Ok(Ok(response)) => return Ok(response),
        Ok(Err(err)) => format!("Replica query failed: {err}"),
        Err(_) => "Replica query timed out after 2 seconds".to_owned(),
    };
    let reason = match edge.pool.connect_options().get_socket() {
        Some(path) => format!("{reason} (QLINKS_DB_SOCKET='{}')", path.display()),
        None => reason,
    };
    tracing::error!(%reason, "edge unavailable");
    if let Some(alerts) = &edge.alerts {
        let _ = alerts.try_send(reason);
    }

    Ok((
        StatusCode::SERVICE_UNAVAILABLE,
        [(header::CACHE_CONTROL, "no-store")],
    )
        .into_response())
}

impl Edge {
    async fn resolve(&self, path: &str) -> Result<Response, sqlx::Error> {
        if path == "api/health_check" {
            sqlx::query("SELECT `short` FROM qlinks_link LIMIT 1")
                .fetch_optional(&self.pool)
                .await?;

            return Ok((
                [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
                "qlinks seems to work!",
            )
                .into_response());
        }

        let target: Option<String> =
            sqlx::query_scalar("SELECT `long` FROM qlinks_link WHERE `short` = ? LIMIT 1")
                .bind(path)
                .fetch_optional(&self.pool)
                .await?;

        Ok(match target {
            Some(url) => redirect(&url, self.powered_by.clone()),
            None => StatusCode::NOT_FOUND.into_response(),
        })
    }
}

// Match Django's iri_to_uri without double-encoding existing percent escapes.
const ESCAPE: &AsciiSet = &CONTROLS
    .add(b' ')
    .add(b'"')
    .add(b'<')
    .add(b'>')
    .add(b'\\')
    .add(b'^')
    .add(b'`')
    .add(b'{')
    .add(b'|')
    .add(b'}');

fn redirect(url: &str, powered_by: HeaderValue) -> Response {
    let allowed = url.split_once("://").is_some_and(|(scheme, rest)| {
        !rest.is_empty()
            && ["http", "https"]
                .iter()
                .any(|s| scheme.eq_ignore_ascii_case(s))
    });
    if !allowed || url.bytes().any(|b| b.is_ascii_control()) {
        return StatusCode::BAD_REQUEST.into_response();
    }

    let location = utf8_percent_encode(url, ESCAPE).to_string();
    (
        StatusCode::FOUND,
        [(header::LOCATION, location)],
        [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
        [("x-powered-by", powered_by)],
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_semantics() {
        for (uri, expected) in [
            ("/?q=1", ""),
            ("/a/b%2Fc+d?ignored", "a/b/c+d"),
            ("/%61pi/health_check", "api/health_check"),
            ("/%252F", "%2F"),
        ] {
            assert_eq!(slug(&uri.parse().unwrap()).unwrap(), expected);
        }
        assert!(slug(&"/%ff".parse().unwrap()).is_err());
    }

    #[test]
    fn django_location_encoding() {
        let response = redirect(
            "https://example.org/é a%20b?q=1&k=[2]#片",
            HeaderValue::from_static(POWERED_BY),
        );

        assert_eq!(response.status(), StatusCode::FOUND);
        assert_eq!(
            response.headers()[header::LOCATION],
            "https://example.org/%C3%A9%20a%20b?q=1&k=[2]#%E7%89%87"
        );
        assert_eq!(response.headers()["x-powered-by"], POWERED_BY);
    }

    #[test]
    fn reject_unsafe_destinations() {
        for url in [
            "javascript:alert(1)",
            "file:///etc",
            "ftp://example.org/file",
            "FTPS://example.org/file",
            "https://example.org/\r\nX: bad",
            "",
        ] {
            assert_eq!(
                redirect(url, HeaderValue::from_static(POWERED_BY)).status(),
                StatusCode::BAD_REQUEST
            );
        }
    }
}
