use ciborium::Value as Cbor;
use p256::ecdsa::signature::Signer;
use p256::ecdsa::{Signature, SigningKey};
use rand::rngs::OsRng;
use rand::RngCore;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

pub struct SoftPasskey {
    key: SigningKey,
    cred_id: Vec<u8>,
}

impl SoftPasskey {
    pub fn new() -> Self {
        let key = SigningKey::random(&mut OsRng);
        let mut cred_id = vec![0_u8; 16];
        OsRng.fill_bytes(&mut cred_id);
        Self { key, cred_id }
    }

    pub fn register(&self, options: &Value, origin: &str, user_verified: bool) -> Value {
        let flags = if user_verified { 0x45 } else { 0x41 };
        self.credential(options, origin, flags, 0, true)
    }

    pub fn authenticate(
        &self,
        options: &Value,
        origin: &str,
        counter: u32,
        user_verified: bool,
    ) -> Value {
        let flags = if user_verified { 0x05 } else { 0x01 };
        self.credential(options, origin, flags, counter, false)
    }

    fn credential(
        &self,
        options: &Value,
        origin: &str,
        flags: u8,
        counter: u32,
        registration: bool,
    ) -> Value {
        let public_key = &options["publicKey"];
        let challenge = public_key["challenge"].as_str().unwrap_or("");
        let rp_id = if registration {
            public_key["rp"]["id"].as_str().unwrap_or("")
        } else {
            public_key["rpId"].as_str().unwrap_or("")
        };
        let kind = if registration {
            "webauthn.create"
        } else {
            "webauthn.get"
        };
        let client = serde_json::to_vec(&json!({
            "type": kind,
            "challenge": challenge,
            "origin": origin,
            "crossOrigin": false
        }))
        .expect("client data");
        let auth_data = if registration {
            let cose = cose_key(&self.key);
            let mut attested = vec![0_u8; 16];
            attested.extend_from_slice(&(self.cred_id.len() as u16).to_be_bytes());
            attested.extend_from_slice(&self.cred_id);
            attested.extend_from_slice(&cose);
            authenticator_data(rp_id, flags, counter, Some(&attested))
        } else {
            authenticator_data(rp_id, flags, counter, None)
        };
        let id = b64url(&self.cred_id);
        if registration {
            let attestation = cbor_map(vec![
                (Cbor::Text("fmt".into()), Cbor::Text("none".into())),
                (Cbor::Text("attStmt".into()), Cbor::Map(vec![])),
                (Cbor::Text("authData".into()), Cbor::Bytes(auth_data)),
            ]);
            json!({
                "id": id,
                "rawId": id,
                "type": "public-key",
                "response": {
                    "clientDataJSON": b64url(&client),
                    "attestationObject": b64url(&attestation),
                },
                "clientExtensionResults": {}
            })
        } else {
            let client_hash = Sha256::digest(&client);
            let mut signed = auth_data.clone();
            signed.extend_from_slice(&client_hash);
            let signature: Signature = self.key.sign(&signed);
            json!({
                "id": id,
                "rawId": id,
                "type": "public-key",
                "response": {
                    "clientDataJSON": b64url(&client),
                    "authenticatorData": b64url(&auth_data),
                    "signature": b64url(signature.to_der().as_bytes()),
                },
                "clientExtensionResults": {}
            })
        }
    }
}

fn authenticator_data(rp_id: &str, flags: u8, counter: u32, attested: Option<&[u8]>) -> Vec<u8> {
    let mut out = Sha256::digest(rp_id.as_bytes()).to_vec();
    out.push(flags);
    out.extend_from_slice(&counter.to_be_bytes());
    if let Some(attested) = attested {
        out.extend_from_slice(attested);
    }
    out
}

fn cose_key(key: &SigningKey) -> Vec<u8> {
    let point = key.verifying_key().to_encoded_point(false);
    let x = point.x().expect("x").to_vec();
    let y = point.y().expect("y").to_vec();
    cbor_map(vec![
        (Cbor::Integer(1.into()), Cbor::Integer(2.into())),
        (Cbor::Integer(3.into()), Cbor::Integer((-7_i64).into())),
        (Cbor::Integer((-1_i64).into()), Cbor::Integer(1.into())),
        (Cbor::Integer((-2_i64).into()), Cbor::Bytes(x)),
        (Cbor::Integer((-3_i64).into()), Cbor::Bytes(y)),
    ])
}

fn cbor_map(entries: Vec<(Cbor, Cbor)>) -> Vec<u8> {
    let mut buf = Vec::new();
    ciborium::ser::into_writer(&Cbor::Map(entries), &mut buf).expect("cbor");
    buf
}

fn b64url(data: &[u8]) -> String {
    const TABLE: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    let mut index = 0;
    while index + 3 <= data.len() {
        let chunk =
            ((data[index] as u32) << 16) | ((data[index + 1] as u32) << 8) | data[index + 2] as u32;
        out.push(TABLE[((chunk >> 18) & 63) as usize] as char);
        out.push(TABLE[((chunk >> 12) & 63) as usize] as char);
        out.push(TABLE[((chunk >> 6) & 63) as usize] as char);
        out.push(TABLE[(chunk & 63) as usize] as char);
        index += 3;
    }
    let rest = data.len() - index;
    if rest == 1 {
        let chunk = (data[index] as u32) << 16;
        out.push(TABLE[((chunk >> 18) & 63) as usize] as char);
        out.push(TABLE[((chunk >> 12) & 63) as usize] as char);
    } else if rest == 2 {
        let chunk = ((data[index] as u32) << 16) | ((data[index + 1] as u32) << 8);
        out.push(TABLE[((chunk >> 18) & 63) as usize] as char);
        out.push(TABLE[((chunk >> 12) & 63) as usize] as char);
        out.push(TABLE[((chunk >> 6) & 63) as usize] as char);
    }
    out
}
