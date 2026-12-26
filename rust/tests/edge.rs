use std::env;

use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode, header},
    response::Response,
};
use sqlx::mysql::{MySqlConnectOptions, MySqlPoolOptions, MySqlSslMode};
use tower::ServiceExt;

async fn request(app: &Router, method: &str, uri: &str) -> Response {
    let req = Request::builder()
        .method(method)
        .uri(uri)
        .body(Body::empty())
        .unwrap();
    app.clone().oneshot(req).await.unwrap()
}

#[tokio::test]
async fn unavailable_replica_is_not_a_cacheable_miss() {
    let pool = MySqlPoolOptions::new().connect_lazy_with(MySqlConnectOptions::new());
    pool.close().await;
    let (tx, mut rx) = tokio::sync::mpsc::channel(1);
    let app = qlinks_edge::router(pool, qlinks_edge::POWERED_BY.parse().unwrap(), Some(tx));

    for path in ["/api/health_check", "/a"] {
        let response = request(&app, "GET", path).await;
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        assert!(rx.try_recv().unwrap().contains("Replica query failed"));
    }

    assert_eq!(
        request(&app, "POST", "/a").await.status(),
        StatusCode::METHOD_NOT_ALLOWED
    );
}

#[tokio::test]
#[ignore = "requires a scratch MariaDB with unix_socket authentication; see README"]
async fn replica_lookups() -> Result<(), Box<dyn std::error::Error>> {
    let options = MySqlConnectOptions::new()
        .socket(env::var("QLINKS_TEST_SOCKET")?)
        .ssl_mode(MySqlSslMode::Disabled)
        .username(&env::var("USER")?)
        .database("test");

    // MariaDB temporary tables are visible only to the connection that created them.
    let pool = MySqlPoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await?;

    sqlx::query(
        "CREATE TEMPORARY TABLE qlinks_link (
            `short` VARCHAR(64) UNIQUE, `long` VARCHAR(512)
        ) CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci",
    )
    .execute(&pool)
    .await?;

    let (tx, mut rx) = tokio::sync::mpsc::channel(1);
    let app = qlinks_edge::router(pool.clone(), "test-edge".parse()?, Some(tx));
    let health = request(&app, "GET", "/api/health_check").await;
    assert_eq!(health.status(), StatusCode::OK);
    assert_eq!(
        to_bytes(health.into_body(), 128).await?,
        "qlinks seems to work!"
    );

    sqlx::query(
        "INSERT INTO qlinks_link VALUES
            ('', 'https://example.org/'),
            ('a/b+c', 'https://example.org/é?q=1#frag'),
            ('api/health_check', 'https://example.org/shadow')",
    )
    .execute(&pool)
    .await?;

    for (path, expected) in [
        ("/", "https://example.org/"),
        ("/A/b+c?ignored=true", "https://example.org/%C3%A9?q=1#frag"),
        ("/a%2Fb+c", "https://example.org/%C3%A9?q=1#frag"),
    ] {
        for method in ["GET", "HEAD"] {
            let response = request(&app, method, path).await;
            assert_eq!(response.status(), StatusCode::FOUND);
            assert_eq!(response.headers()[header::LOCATION], expected);
            assert_eq!(response.headers()["x-powered-by"], "test-edge");
            assert!(to_bytes(response.into_body(), 128).await?.is_empty());
        }
    }

    assert_eq!(
        request(&app, "GET", "/api/health_check").await.status(),
        StatusCode::OK
    );

    sqlx::query("DELETE FROM qlinks_link WHERE `short` = ''")
        .execute(&pool)
        .await?;
    assert_eq!(
        request(&app, "GET", "/").await.status(),
        StatusCode::NOT_FOUND
    );
    assert!(rx.try_recv().is_err());
    Ok(())
}
