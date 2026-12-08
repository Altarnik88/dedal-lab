//! WebAuthn passkeys via webauthn-rs.
//!
//! Registration and authentication both require user verification. Ceremony
//! state stays in process memory, is single-use, and is not returned to the
//! browser. A sign counter that does not advance after a non-zero value is
//! rejected by the library and left unchanged here.

use serde_json::Value;
use uuid::Uuid;
use webauthn_rs::prelude::{
    AuthenticationResult, CredentialID, Passkey, PasskeyAuthentication, PasskeyRegistration,
    PublicKeyCredential, RegisterPublicKeyCredential, Webauthn, WebauthnError,
};

pub(crate) enum Ceremony {
    Register(PasskeyRegistration),
    Authenticate(PasskeyAuthentication),
}

pub(crate) enum PasskeyFail {
    Invalid,
    UserVerification,
    SignCount,
}

pub(crate) fn begin_registration(
    webauthn: &Webauthn,
    user_id: Uuid,
    login: &str,
    exclude: Vec<Vec<u8>>,
) -> Result<(Value, PasskeyRegistration), ()> {
    let exclude = if exclude.is_empty() {
        None
    } else {
        Some(exclude.into_iter().map(CredentialID::from).collect())
    };
    let (response, state) = webauthn
        .start_passkey_registration(user_id, login, login, exclude)
        .map_err(|_| ())?;
    let json = serde_json::to_value(&response).map_err(|_| ())?;
    Ok((json, state))
}

pub(crate) fn complete_registration(
    webauthn: &Webauthn,
    body: &Value,
    state: &PasskeyRegistration,
) -> Result<Passkey, PasskeyFail> {
    let credential: RegisterPublicKeyCredential =
        serde_json::from_value(body.clone()).map_err(|_| PasskeyFail::Invalid)?;
    match webauthn.finish_passkey_registration(&credential, state) {
        Ok(passkey) => Ok(passkey),
        Err(err) => Err(classify(err)),
    }
}

pub(crate) fn begin_authentication(
    webauthn: &Webauthn,
    passkeys: &[Passkey],
) -> Result<(Value, PasskeyAuthentication), ()> {
    if passkeys.is_empty() {
        return Err(());
    }
    let (response, state) = webauthn
        .start_passkey_authentication(passkeys)
        .map_err(|_| ())?;
    let json = serde_json::to_value(&response).map_err(|_| ())?;
    Ok((json, state))
}

pub(crate) fn complete_authentication(
    webauthn: &Webauthn,
    body: &Value,
    state: &PasskeyAuthentication,
) -> Result<AuthenticationResult, PasskeyFail> {
    let credential: PublicKeyCredential =
        serde_json::from_value(body.clone()).map_err(|_| PasskeyFail::Invalid)?;
    match webauthn.finish_passkey_authentication(&credential, state) {
        Ok(result) if result.user_verified() => Ok(result),
        Ok(_) => Err(PasskeyFail::UserVerification),
        Err(err) => Err(classify(err)),
    }
}

pub(crate) fn passkey_id(passkey: &Passkey) -> Vec<u8> {
    Vec::<u8>::from(passkey.cred_id().clone())
}

fn classify(err: WebauthnError) -> PasskeyFail {
    match err {
        WebauthnError::UserNotVerified => PasskeyFail::UserVerification,
        WebauthnError::CredentialPossibleCompromise => PasskeyFail::SignCount,
        _ => PasskeyFail::Invalid,
    }
}
