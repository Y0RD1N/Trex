//! Avisos al móvil con la app cerrada: Web Push (RFC 8030, 8291 y 8292).
//!
//! El móvil que los activa da la dirección que le asignó su navegador (Apple, Google, Mozilla o Microsoft) y sus
//! claves. Lo que se manda va cifrado para él: ese servicio solo ve que hay un aviso. Se firma con una clave
//! propia de este equipo, sin ninguna cuenta. Lo que se guarda y a quién se avisa lo lleva `remote`.
use std::time::Duration;

use aws_lc_rs::agreement::{self, PrivateKey, UnparsedPublicKey, ECDH_P256};
use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_FIXED_SIGNING};
use aws_lc_rs::{aead, hkdf};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::remote::{now_ms, random_bytes};

/// Los servicios de avisos de los navegadores. A ninguna otra dirección se manda nada.
const SERVICES: [&str; 4] = ["push.apple.com", "fcm.googleapis.com", "push.services.mozilla.com", "notify.windows.com"];
/// Exigen un contacto con esta forma. Trex no manda el de la persona.
const CONTACT: &str = "mailto:trex@example.com";
/// Un aviso que no se pudo entregar en este tiempo ya no interesa.
const EXPIRES: Duration = Duration::from_secs(4 * 60 * 60);
const SIGNED_FOR: u64 = 12 * 60 * 60;
/// Lo que admiten todos los servicios es 4096 bytes ya cifrado.
const MAX_TEXT: usize = 3_000;
const RECORD: u32 = 4096;
const TIMEOUT: Duration = Duration::from_secs(15);
const RETRY: [Duration; 2] = [Duration::from_secs(2), Duration::from_secs(15)];

/// Dónde y cómo se avisa a un móvil: lo que devuelve `PushSubscription.toJSON()`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Subscription { pub endpoint: String, pub keys: Keys }

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Keys { pub p256dh: String, pub auth: String }

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Failed {
    /// Ese móvil ya no quiere avisos o borró la app: su dirección no volverá a valer.
    Gone,
    Other(String),
}

fn decode(text: &str) -> Option<Vec<u8>> { URL_SAFE_NO_PAD.decode(text.trim_end_matches('=')).ok() }

impl Subscription {
    /// Solo `https` y solo a los servicios conocidos.
    pub fn check(&self) -> Result<(), String> {
        self.host().ok_or("Este navegador usa un servicio de avisos que Trex no conoce.")?;
        let (Some(key), Some(auth)) = (decode(&self.keys.p256dh), decode(&self.keys.auth)) else { return Err("Las claves de los avisos no son válidas.".into()) };
        if key.len() != 65 || key[0] != 4 || auth.len() != 16 { return Err("Las claves de los avisos no son válidas.".into()); }
        Ok(())
    }

    fn host(&self) -> Option<String> {
        if self.endpoint.len() > 2_048 { return None; }
        let url = reqwest::Url::parse(&self.endpoint).ok()?;
        let host = url.host_str()?.to_ascii_lowercase();
        let known = SERVICES.iter().any(|service| host == *service || host.strip_suffix(service).is_some_and(|rest| rest.ends_with('.')));
        (url.scheme() == "https" && url.port().is_none() && url.username().is_empty() && known).then_some(host)
    }
}

/// Una clave nueva para firmar, como se guarda.
pub(crate) fn new_key() -> Result<String, String> {
    let made = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &SystemRandom::new()).map_err(|_| "No se pudo crear la clave de los avisos.")?;
    Ok(URL_SAFE_NO_PAD.encode(made.as_ref()))
}

fn signer(key: &str) -> Result<EcdsaKeyPair, String> {
    decode(key).and_then(|bytes| EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &bytes).ok()).ok_or_else(|| "La clave de los avisos está dañada.".into())
}

/// Lo que necesita el navegador para suscribirse (`applicationServerKey`).
pub(crate) fn public_key(key: &str) -> Result<String, String> { Ok(URL_SAFE_NO_PAD.encode(signer(key)?.public_key().as_ref())) }

fn authorization(key: &str, host: &str, now: u64) -> Result<String, String> {
    let signer = signer(key)?;
    let part = |value: serde_json::Value| URL_SAFE_NO_PAD.encode(value.to_string());
    let claims = format!("{}.{}", part(json!({ "typ": "JWT", "alg": "ES256" })), part(json!({ "aud": format!("https://{host}"), "exp": now / 1000 + SIGNED_FOR, "sub": CONTACT })));
    let signature = signer.sign(&SystemRandom::new(), claims.as_bytes()).map_err(|_| "No se pudo firmar el aviso.")?;
    Ok(format!("vapid t={claims}.{}, k={}", URL_SAFE_NO_PAD.encode(signature.as_ref()), URL_SAFE_NO_PAD.encode(signer.public_key().as_ref())))
}

struct Bytes(usize);
impl hkdf::KeyType for Bytes { fn len(&self) -> usize { self.0 } }

fn derive<const N: usize>(salt: &[u8], secret: &[u8], info: &[&[u8]]) -> Option<[u8; N]> {
    let mut out = [0; N];
    hkdf::Salt::new(hkdf::HKDF_SHA256, salt).extract(secret).expand(info, Bytes(N)).ok()?.fill(&mut out).ok()?;
    Some(out)
}

/// `aes128gcm` en un solo registro (RFC 8188), con la clave que solo pueden calcular este equipo y ese móvil.
fn seal(text: &[u8], theirs: &[u8], auth: &[u8], mine: &PrivateKey, salt: &[u8; 16]) -> Option<Vec<u8>> {
    let public = mine.compute_public_key().ok()?;
    let shared = agreement::agree(mine, UnparsedPublicKey::new(&ECDH_P256, theirs), (), |secret| Ok(secret.to_vec())).ok()?;
    let input: [u8; 32] = derive(auth, &shared, &[b"WebPush: info\0", theirs, public.as_ref()])?;
    let key: [u8; 16] = derive(salt, &input, &[b"Content-Encoding: aes128gcm\0"])?;
    let nonce: [u8; 12] = derive(salt, &input, &[b"Content-Encoding: nonce\0"])?;
    // El 2 marca el final del último registro.
    let mut sealed = [text, &[2]].concat();
    let key = aead::LessSafeKey::new(aead::UnboundKey::new(&aead::AES_128_GCM, &key).ok()?);
    key.seal_in_place_append_tag(aead::Nonce::assume_unique_for_key(nonce), aead::Aad::empty(), &mut sealed).ok()?;
    let mut body = salt.to_vec();
    body.extend(RECORD.to_be_bytes());
    body.push(public.as_ref().len() as u8);
    body.extend(public.as_ref());
    body.extend(sealed);
    Some(body)
}

/// Manda un aviso y espera a que el servicio lo acepte. `topic`: uno sin entregar se cambia por el nuevo del mismo asunto.
/// Bloquea: es para un hilo aparte.
pub(crate) fn send(key: &str, to: &Subscription, text: &str, topic: &str) -> Result<(), Failed> {
    let other = |error: &str| Failed::Other(error.into());
    to.check().map_err(Failed::Other)?;
    if text.len() > MAX_TEXT { return Err(other("El aviso es demasiado largo.")); }
    let host = to.host().ok_or_else(|| other("Dirección de avisos no válida."))?;
    let (theirs, auth) = (decode(&to.keys.p256dh).unwrap_or_default(), decode(&to.keys.auth).unwrap_or_default());
    let body = PrivateKey::generate(&ECDH_P256).ok().zip(random_bytes::<16>().ok())
        .and_then(|(mine, salt)| seal(text.as_bytes(), &theirs, &auth, &mine, &salt)).ok_or_else(|| other("No se pudo cifrar el aviso."))?;
    let client = reqwest::blocking::Client::builder().timeout(TIMEOUT).redirect(reqwest::redirect::Policy::none()).build().map_err(|error| Failed::Other(error.to_string()))?;
    let mut waits = RETRY.iter();
    loop {
        let sent = client.post(&to.endpoint).header("authorization", authorization(key, &host, now_ms()).map_err(Failed::Other)?)
            .header("content-encoding", "aes128gcm").header("content-type", "application/octet-stream")
            .header("ttl", EXPIRES.as_secs().to_string()).header("urgency", "high").header("topic", topic).body(body.clone()).send();
        let (again, failed) = match sent {
            Ok(answer) if answer.status().is_success() => return Ok(()),
            Ok(answer) if matches!(answer.status().as_u16(), 404 | 410) => return Err(Failed::Gone),
            Ok(answer) => {
                let status = answer.status();
                let reason: String = answer.text().unwrap_or_default().chars().take(200).collect();
                (status.as_u16() == 429 || status.is_server_error(), format!("El servicio de avisos respondió {}: {}", status.as_u16(), reason.trim()))
            }
            // Sin la dirección, que identifica al móvil.
            Err(error) => (true, format!("No se pudo llegar al servicio de avisos: {}", error.without_url())),
        };
        match waits.next() { Some(wait) if again => std::thread::sleep(*wait), _ => return Err(Failed::Other(failed)) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aws_lc_rs::signature::{UnparsedPublicKey as Verifier, ECDSA_P256_SHA256_FIXED};

    fn subscription(endpoint: &str) -> Subscription {
        Subscription { endpoint: endpoint.into(), keys: Keys {
            p256dh: "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4".into(), auth: "BTBZMqHH6r4Tts7J_aSIgg".into() } }
    }

    /// El ejemplo de la norma (RFC 8291, apartado 5): mismas claves, mismos bytes.
    #[test]
    fn a_notice_is_sealed_as_the_standard_says() {
        let bytes = |text: &str| decode(text).unwrap();
        let to = subscription("https://web.push.apple.com/x").keys;
        let mine = PrivateKey::from_private_key(&ECDH_P256, &bytes("yfWPiYE-n46HLnH0KqZOF1fJJU3MYrct3AELtAQ-oRw")).unwrap();
        let salt: [u8; 16] = bytes("DGv6ra1nlYgDCS1FRnbzlw").try_into().unwrap();
        let sealed = seal(b"When I grow up, I want to be a watermelon", &bytes(&to.p256dh), &bytes(&to.auth), &mine, &salt).unwrap();
        assert_eq!(URL_SAFE_NO_PAD.encode(sealed), "DGv6ra1nlYgDCS1FRnbzlwAAEABBBP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A_yl95bQpu6cVPTpK4Mqgkf1CXztLVBSt2Ks3oZwbuwXPXLWyouBWLVWGNWQexSgSxsj_Qulcy4a-fN");
    }

    #[test]
    fn it_is_signed_with_the_key_of_this_computer() {
        let key = new_key().unwrap();
        let header = authorization(&key, "web.push.apple.com", 1_000_000).unwrap();
        let (token, public) = header.strip_prefix("vapid t=").unwrap().split_once(", k=").unwrap();
        assert_eq!(public, public_key(&key).unwrap());
        let (signed, signature) = token.rsplit_once('.').unwrap();
        Verifier::new(&ECDSA_P256_SHA256_FIXED, decode(public).unwrap()).verify(signed.as_bytes(), &decode(signature).unwrap()).unwrap();
        let claims: serde_json::Value = serde_json::from_slice(&decode(signed.split_once('.').unwrap().1).unwrap()).unwrap();
        assert_eq!(claims, json!({ "aud": "https://web.push.apple.com", "exp": 1_000 + SIGNED_FOR, "sub": CONTACT }));
        assert!(public_key("no es una clave").is_err());
    }

    #[test]
    fn only_the_services_of_the_browsers_are_called() {
        for good in ["https://web.push.apple.com/QK1", "https://fcm.googleapis.com/fcm/send/x", "https://updates.push.services.mozilla.com/wpush/v2/x", "https://wns2-db5p.notify.windows.com/w/?token=x"] {
            assert_eq!(subscription(good).check(), Ok(()), "{good}");
        }
        for bad in ["http://web.push.apple.com/x", "https://push.apple.com.malo.example/x", "https://malopush.apple.com/x", "https://127.0.0.1/x", "https://web.push.apple.com:8443/x", "https://a@web.push.apple.com/x", "no"] {
            assert!(subscription(bad).check().is_err(), "{bad}");
        }
        let mut short = subscription("https://web.push.apple.com/x");
        short.keys.auth = "BTBZ".into();
        assert!(short.check().is_err());
    }
}
