//! Vercel serverless function: GET / (service info)

use serde_json::json;
use vercel_runtime::{run, Body, Error, Request, Response, StatusCode};

#[tokio::main]
async fn main() -> Result<(), Error> {
    run(handler).await
}

pub async fn handler(_req: Request) -> Result<Response<Body>, Error> {
    let body = json!({
        "msg": "FlareSolverr is ready!",
        "version": flaresolverr_rs::VERSION,
        "userAgent": flaresolverr_rs::backend::extract_user_agent_from_json(
            include_str!("../cfsolve/profiles/safari-26-ios.json")
        ).unwrap_or_else(|| "cfsolve (native solver)".to_string()),
    });
    Ok(Response::builder()
        .status(StatusCode::OK)
        .header("Content-Type", "application/json")
        .body(body.to_string().into())?)
}
