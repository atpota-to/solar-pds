//! What this server says of itself to a client that has never met it.
//!
//! Two documents at fixed paths. A client asks the server an account lives
//! on which server signs people in, and asks that one what it can do and
//! where. Here both are the same server. Nothing is said that is not built:
//! a client goes by these, and picks the one signature algorithm, the one
//! PKCE method and the ways of answering that are listed.
//!
//! In the templates `@` stands for the server's origin.

use alloc::string::String;

/// What `/.well-known/oauth-protected-resource` holds. The scopes are left
/// empty, as the reference leaves them: they are the other document's to
/// list.
const PROTECTED_RESOURCE: &str = concat!(
    r#"{"resource":"@","#,
    r#""authorization_servers":["@"],"#,
    r#""scopes_supported":[],"#,
    r#""bearer_methods_supported":["header"]}"#,
);

/// What `/.well-known/oauth-authorization-server` holds.
///
/// `require_request_uri_registration` is there because the specification
/// says it must not be false. The `request_uri` it is about is the one this
/// server hands out itself.
const AUTHORIZATION_SERVER: &str = concat!(
    r#"{"issuer":"@","#,
    r#""authorization_endpoint":"@/oauth/authorize","#,
    r#""token_endpoint":"@/oauth/token","#,
    r#""pushed_authorization_request_endpoint":"@/oauth/par","#,
    r#""revocation_endpoint":"@/oauth/revoke","#,
    r#""jwks_uri":"@/oauth/jwks","#,
    r#""protected_resources":["@"],"#,
    r#""scopes_supported":["atproto","transition:generic","transition:email","transition:chat.bsky"],"#,
    r#""subject_types_supported":["public"],"#,
    r#""response_types_supported":["code"],"#,
    r#""response_modes_supported":["query","fragment"],"#,
    r#""grant_types_supported":["authorization_code","refresh_token"],"#,
    r#""code_challenge_methods_supported":["S256"],"#,
    r#""prompt_values_supported":["none","login","consent","select_account"],"#,
    r#""token_endpoint_auth_methods_supported":["none","private_key_jwt"],"#,
    r#""token_endpoint_auth_signing_alg_values_supported":["ES256"],"#,
    r#""dpop_signing_alg_values_supported":["ES256"],"#,
    r#""authorization_response_iss_parameter_supported":true,"#,
    r#""client_id_metadata_document_supported":true,"#,
    r#""request_parameter_supported":false,"#,
    r#""require_pushed_authorization_requests":true,"#,
    r#""require_request_uri_registration":true}"#,
);

/// The JSON at `/.well-known/oauth-protected-resource`. `origin` is
/// `https://` and the server's hostname, with nothing after it.
pub fn protected_resource(origin: &str) -> String {
    PROTECTED_RESOURCE.replace('@', origin)
}

/// The JSON at `/.well-known/oauth-authorization-server`, for the same
/// origin.
pub fn authorization_server(origin: &str) -> String {
    AUTHORIZATION_SERVER.replace('@', origin)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn read(json: String) -> Value {
        serde_json::from_str(&json).unwrap()
    }

    #[test]
    fn the_resource_names_itself_as_the_server_that_signs_people_in() {
        assert_eq!(
            read(protected_resource("https://pds.example.com")),
            json!({
                "resource": "https://pds.example.com",
                "authorization_servers": ["https://pds.example.com"],
                "scopes_supported": [],
                "bearer_methods_supported": ["header"],
            })
        );
    }

    #[test]
    fn the_authorization_server_says_what_is_built_and_no_more() {
        assert_eq!(
            read(authorization_server("https://pds.example.com")),
            json!({
                "issuer": "https://pds.example.com",
                "authorization_endpoint": "https://pds.example.com/oauth/authorize",
                "token_endpoint": "https://pds.example.com/oauth/token",
                "pushed_authorization_request_endpoint": "https://pds.example.com/oauth/par",
                "revocation_endpoint": "https://pds.example.com/oauth/revoke",
                "jwks_uri": "https://pds.example.com/oauth/jwks",
                "protected_resources": ["https://pds.example.com"],
                "scopes_supported": [
                    "atproto", "transition:generic", "transition:email", "transition:chat.bsky",
                ],
                "subject_types_supported": ["public"],
                "response_types_supported": ["code"],
                "response_modes_supported": ["query", "fragment"],
                "grant_types_supported": ["authorization_code", "refresh_token"],
                "code_challenge_methods_supported": ["S256"],
                "prompt_values_supported": ["none", "login", "consent", "select_account"],
                "token_endpoint_auth_methods_supported": ["none", "private_key_jwt"],
                "token_endpoint_auth_signing_alg_values_supported": ["ES256"],
                "dpop_signing_alg_values_supported": ["ES256"],
                "authorization_response_iss_parameter_supported": true,
                "client_id_metadata_document_supported": true,
                "request_parameter_supported": false,
                "require_pushed_authorization_requests": true,
                "require_request_uri_registration": true,
            })
        );
    }
}
