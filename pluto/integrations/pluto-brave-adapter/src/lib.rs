//! Optional upstream `brave/adblock-rust` 0.14 engine adapter.
//! Compiles in online/CI environments to load full EasyList, EasyPrivacy, and uBlock Origin
//! filter lists into Brave's native FlatBuffers binary format with minimal RAM.

use adblock::Engine;
use adblock::request::Request;

pub struct BraveCoreShields {
    engine: Engine,
}

impl BraveCoreShields {
    /// Build from standard ABP/EasyList/uBO filter list strings.
    pub fn from_rules(rules: &[&str]) -> Self {
        Self {
            engine: Engine::new_with_list_text(rules.join("\n")),
        }
    }

    /// Check a network request against Brave's native adblock-rust engine.
    pub fn should_block(&self, url: &str, source_url: &str, request_type: &str) -> bool {
        let Ok(req) = Request::new(url, source_url, request_type, "GET") else {
            return false;
        };
        self.engine.check_network_request(&req).should_block()
    }

    /// Serialize compiled rules to a compact binary cache for instant cold starts.
    pub fn serialize(&self) -> Vec<u8> {
        self.engine.serialize()
    }
}
