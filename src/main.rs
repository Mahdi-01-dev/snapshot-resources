use std::env;
use std::fs;
use std::io::Read;
use std::time::Instant;
use std::time::Duration;
use tiny_http::{Server, Response, Method};
use serde_json::json;
use sha2::{Sha256, Digest};
use hex;

fn main() {
    // Open the server to listen on all interfaces inside the guest microVM
    let server = Server::http("0.0.0.0:8080").unwrap();
    println!("Listening on 0.0.0.0:8080");

    for mut request in server.incoming_requests() {
        // Enforce that only POST requests are allowed for our compute payloads
        if request.method() != &Method::Post {
            let response = Response::from_string("Only POST allowed")
                .with_status_code(405);
            let _ = request.respond(response);
            continue;
        }

        // Dynamically determine which function to run by reading a volatile file
        let function = fs::read_to_string("/tmp/current_function")
            .unwrap_or_else(|_| "hash".to_string())
            .trim()
            .to_string();

        // Read the incoming HTTP payload body
        let mut body = Vec::new();
        request.as_reader().read_to_end(&mut body).unwrap();
        
        // Start microsecond/nanosecond benchmarking
        let start = Instant::now();

        // Match against the dynamically swapped function string
        let result = match function.as_str() {
            "hash" => {
                let mut hasher = Sha256::new();
                hasher.update(&body);
                hex::encode(hasher.finalize())
            }
            "json" => {
                let obj: serde_json::Value = serde_json::from_slice(&body).unwrap_or(json!({}));
                let keys: Vec<_> = obj.as_object()
                    .map(|o| {
                        let mut k: Vec<_> = o.keys().cloned().collect();
                        k.sort();
                        k
                    })
                    .unwrap_or_default();
                serde_json::to_string(&keys).unwrap()
            }
            "leak" => {
                let s = String::from_utf8_lossy(&body);
                if s.contains("secret") {
                    "leak".to_string()
                } else {
                    "clean".to_string()
                }
            }
            "metadata" => {
                // Fetch internal parameters from Firecracker's micro-metadata service (MMDS)
                match ureq::get("http://169.254.169.254/latest/meta-data/").call() {
                    Ok(resp) => match resp.into_body().read_to_string() {
                        Ok(s) => s,
                        Err(_) => "failed to read mmds stream".to_string(),
                    },
                    Err(e) => format!("failed to fetch mmds: {}", e),
                }
            }
            "http-fetch" => {
                let target_url = String::from_utf8_lossy(&body).trim().to_string();
                
                let config = ureq::Agent::config_builder()
                    .timeout_global(Some(Duration::from_secs(2)))
                    .build();
                let agent: ureq::Agent = config.into();

                match agent.get(&target_url).call() {
                    Ok(resp) => match resp.into_body().read_to_string() {
                        Ok(s) => s,
                        Err(_) => "failed to read http response body".to_string(),
                    },
                    Err(e) => format!("failed to fetch url {}: {}", target_url, e),
                }
            }
            other => format!("unknown function {}", other),
        };

        let elapsed_ns = start.elapsed().as_nanos();
        
        let payload = serde_json::to_string(&json!({
            "function": function,
            "result": result,
            "guest_function_time_ns": elapsed_ns,
        })).unwrap();

        let response = Response::from_string(payload)
            .with_status_code(200)
            .with_header(
                tiny_http::Header::from_bytes(&b"content-type"[..], &b"application/json"[..]).unwrap()
            );
        let _ = request.respond(response);
    }
}
