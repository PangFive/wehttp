//! Local certificate authority used to read HTTPS traffic, plus TLS client
//! settings for talking to real servers. Supports both generated P-256 CAs
//! and imported custom CAs (RSA or P-256 PEM keys) in pure Rust (RustCrypto),
//! RSA-2048 leaf certs with HTTP Toolkit-compatible Certificate Transparency
//! SCTs (RFC 6962), and dynamic TLS SNI resolution.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use p256::ecdsa::signature::Signer;
use p256::ecdsa::{Signature, SigningKey as EcKey};
use rcgen::{
    BasicConstraints, CertificateParams, CustomExtension, DistinguishedName, DnType,
    ExtendedKeyUsagePurpose, IsCa, Issuer, KeyIdMethod, KeyUsagePurpose, PublicKeyData,
    SignatureAlgorithm,
};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::server::{ClientHello, ResolvesServerCert};
use rustls::sign::CertifiedKey;
use sha2::Digest;

/// A P-256 ECDSA key that rcgen can sign with.
pub struct Key {
    sk: EcKey,
    public: Vec<u8>,
}

impl Key {
    fn from_bytes(bytes: &[u8]) -> Result<Key, String> {
        let sk = EcKey::from_slice(bytes).map_err(|e| format!("bad key: {e}"))?;
        let public = sk.verifying_key().to_sec1_point(false).as_bytes().to_vec();
        Ok(Key { sk, public })
    }

    fn from_pkcs8_pem(pem_str: &str) -> Result<Key, String> {
        use p256::pkcs8::DecodePrivateKey;
        let sk = EcKey::from_pkcs8_pem(pem_str).map_err(|e| format!("bad P-256 PEM: {e}"))?;
        let public = sk.verifying_key().to_sec1_point(false).as_bytes().to_vec();
        Ok(Key { sk, public })
    }

    fn generate() -> Result<(Key, Vec<u8>), String> {
        for _ in 0..16 {
            let mut b = [0u8; 32];
            getrandom::fill(&mut b).map_err(|e| format!("no randomness: {e}"))?;
            if let Ok(k) = Key::from_bytes(&b) {
                return Ok((k, b.to_vec()));
            }
        }
        Err("could not generate a key".into())
    }
}

impl PublicKeyData for Key {
    fn der_bytes(&self) -> &[u8] {
        &self.public
    }
    fn algorithm(&self) -> &'static SignatureAlgorithm {
        &rcgen::PKCS_ECDSA_P256_SHA256
    }
}

impl rcgen::SigningKey for Key {
    fn sign(&self, msg: &[u8]) -> Result<Vec<u8>, rcgen::Error> {
        let sig: Signature = self.sk.sign(msg);
        Ok(sig.to_der().to_bytes().to_vec())
    }
}

/// An RSA-2048 leaf key (matches HTTP Toolkit's `mockttp` `keyLength: 2048`).
struct RsaLeafKey {
    pkcs1_pub: Vec<u8>,
    pkcs8_der: Vec<u8>,
}

impl RsaLeafKey {
    fn load_or_generate(cache_dir: &Path) -> Result<RsaLeafKey, String> {
        use rsa::pkcs1::EncodeRsaPublicKey;
        use rsa::pkcs8::{DecodePrivateKey, EncodePrivateKey};

        let path = cache_dir.join("reqscope-leaf-rsa2048.der");
        let sk = std::fs::read(&path)
            .ok()
            .and_then(|bytes| rsa::PrivateKey::from_pkcs8_der(&bytes).ok());

        let sk = match sk {
            Some(k) => k,
            None => {
                let mut rng = getrandom::rand_core::UnwrapErr(getrandom::SysRng);
                let k = rsa::PrivateKey::new(&mut rng, 2048)
                    .map_err(|e| format!("generating RSA-2048 leaf key: {e}"))?;
                if let Ok(doc) = k.to_pkcs8_der() {
                    let _ = std::fs::write(&path, doc.as_bytes());
                }
                k
            }
        };

        let pkcs1_pub = sk
            .to_public_key()
            .to_pkcs1_der()
            .map_err(|e| format!("RSA leaf pubkey DER: {e}"))?
            .as_bytes()
            .to_vec();
        let pkcs8_der = sk
            .to_pkcs8_der()
            .map_err(|e| format!("RSA leaf PKCS#8 DER: {e}"))?
            .as_bytes()
            .to_vec();

        Ok(RsaLeafKey {
            pkcs1_pub,
            pkcs8_der,
        })
    }
}

impl PublicKeyData for RsaLeafKey {
    fn der_bytes(&self) -> &[u8] {
        &self.pkcs1_pub
    }
    fn algorithm(&self) -> &'static SignatureAlgorithm {
        &rcgen::PKCS_RSA_SHA256
    }
}

/// CA private key: either generated/imported P-256 ECDSA or imported RSA (PKCS#8 / PKCS#1 PEM).
pub enum CaKey {
    P256(Key),
    Rsa {
        sk: rsa::PrivateKey,
        pkcs1_pub: Vec<u8>,
    },
}

impl CaKey {
    fn from_pem(pem_str: &str) -> Result<CaKey, String> {
        use rsa::pkcs1::{DecodeRsaPrivateKey, EncodeRsaPublicKey};
        use rsa::pkcs8::DecodePrivateKey;

        if let Ok(sk) = rsa::PrivateKey::from_pkcs8_pem(pem_str) {
            let pkcs1_pub = sk
                .to_public_key()
                .to_pkcs1_der()
                .map_err(|e| format!("RSA pubkey DER: {e}"))?
                .as_bytes()
                .to_vec();
            return Ok(CaKey::Rsa { sk, pkcs1_pub });
        }
        if let Ok(sk) = rsa::PrivateKey::from_pkcs1_pem(pem_str) {
            let pkcs1_pub = sk
                .to_public_key()
                .to_pkcs1_der()
                .map_err(|e| format!("RSA pubkey DER: {e}"))?
                .as_bytes()
                .to_vec();
            return Ok(CaKey::Rsa { sk, pkcs1_pub });
        }
        if let Ok(k) = Key::from_pkcs8_pem(pem_str) {
            return Ok(CaKey::P256(k));
        }
        if let Some(raw) = unhex(pem_str) {
            if let Ok(k) = Key::from_bytes(&raw) {
                return Ok(CaKey::P256(k));
            }
        }
        Err("Unsupported CA private key format (expected RSA PKCS#8/PKCS#1 PEM or P-256 ECDSA PEM)".into())
    }

    fn sign_raw(&self, msg: &[u8]) -> Result<Vec<u8>, String> {
        match self {
            CaKey::P256(k) => {
                let sig: Signature = k.sk.sign(msg);
                Ok(sig.to_der().to_bytes().to_vec())
            }
            CaKey::Rsa { sk, .. } => {
                use rsa::signature::{SignatureEncoding, Signer as RsaSigner};
                let signer = rsa::pkcs1v15::SigningKey::<sha2::Sha256>::new(sk.clone());
                let sig = signer.sign(msg);
                Ok(sig.to_bytes().to_vec())
            }
        }
    }
}

impl PublicKeyData for CaKey {
    fn der_bytes(&self) -> &[u8] {
        match self {
            CaKey::P256(k) => k.der_bytes(),
            CaKey::Rsa { pkcs1_pub, .. } => pkcs1_pub,
        }
    }
    fn algorithm(&self) -> &'static SignatureAlgorithm {
        match self {
            CaKey::P256(_) => &rcgen::PKCS_ECDSA_P256_SHA256,
            CaKey::Rsa { .. } => &rcgen::PKCS_RSA_SHA256,
        }
    }
}

impl rcgen::SigningKey for CaKey {
    fn sign(&self, msg: &[u8]) -> Result<Vec<u8>, rcgen::Error> {
        self.sign_raw(msg).map_err(|_| rcgen::Error::KeyGenerationUnavailable)
    }
}

// ---------------------------------------------------------------- CT / SCT (RFC 6962)

const P256_ORDER: [u8; 32] = [
    0xFF, 0xFF, 0xFF, 0xFF, 0x00, 0x00, 0x00, 0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
    0xBC, 0xE6, 0xFA, 0xAD, 0xA7, 0x17, 0x9E, 0x84, 0xF3, 0xB9, 0xCA, 0xC2, 0xFC, 0x63, 0x25, 0x51,
];

const P256_SPKI_PREFIX: [u8; 26] = [
    0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x08, 0x2a,
    0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07, 0x03, 0x42, 0x00,
];

/// OID 1.3.6.1.4.1.11129.2.4.2 (CT Precertificate SCTs) encoded as DER TLV.
const OID_CT_PRECERT_SCTS_TLV: [u8; 12] = [
    0x06, 0x0a, 0x2b, 0x06, 0x01, 0x04, 0x01, 0xd6, 0x79, 0x02, 0x04, 0x02,
];

fn hmac_sha256(key: &[u8], msg: &[u8]) -> [u8; 32] {
    let mut k = [0u8; 64];
    if key.len() > 64 {
        let h = sha2::Sha256::digest(key);
        k[..32].copy_from_slice(&h);
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let mut ipad = [0x36u8; 64];
    let mut opad = [0x5cu8; 64];
    for i in 0..64 {
        ipad[i] ^= k[i];
        opad[i] ^= k[i];
    }
    let mut inner = sha2::Sha256::new();
    inner.update(ipad);
    inner.update(msg);
    let inner_hash = inner.finalize();

    let mut outer = sha2::Sha256::new();
    outer.update(opad);
    outer.update(inner_hash);
    outer.finalize().into()
}

fn hkdf_sha256_32(ikm: &[u8], salt: &[u8], info: &[u8]) -> [u8; 32] {
    let prk = hmac_sha256(salt, ikm);
    let mut t1_in = Vec::with_capacity(info.len() + 1);
    t1_in.extend_from_slice(info);
    t1_in.push(0x01);
    hmac_sha256(&prk, &t1_in)
}

fn reduce_mod_p256_order(mut val: [u8; 32]) -> [u8; 32] {
    if val >= P256_ORDER {
        let mut borrow = 0u16;
        for i in (0..32).rev() {
            let a = val[i] as i32;
            let b = P256_ORDER[i] as i32 + borrow as i32;
            if a < b {
                val[i] = (a + 256 - b) as u8;
                borrow = 1;
            } else {
                val[i] = (a - b) as u8;
                borrow = 0;
            }
        }
    }
    if val == [0u8; 32] {
        val[31] = 1;
    }
    val
}

struct CtLogOperator {
    sk: EcKey,
    log_id: [u8; 32],
}

impl CtLogOperator {
    /// Derives the exact 2 deterministic CT log operators that HTTP Toolkit / mockttp
    /// injects into Android's Conscrypt CT log list from the CA's SPKI DER bytes.
    fn derive_pair(ca_spki_der: &[u8]) -> Result<[CtLogOperator; 2], String> {
        let mut ops = Vec::with_capacity(2);
        for idx in [1u8, 2u8] {
            let info = format!("log-operator-{idx}");
            let raw = hkdf_sha256_32(ca_spki_der, b"httptoolkit-ct", info.as_bytes());
            let scalar = reduce_mod_p256_order(raw);
            let sk = EcKey::from_slice(&scalar)
                .map_err(|e| format!("CT operator {idx} key: {e}"))?;
            let pub_point = sk.verifying_key().to_sec1_point(false);
            let mut pub_spki = Vec::with_capacity(26 + pub_point.as_bytes().len());
            pub_spki.extend_from_slice(&P256_SPKI_PREFIX);
            pub_spki.extend_from_slice(pub_point.as_bytes());
            let log_id: [u8; 32] = sha2::Sha256::digest(&pub_spki).into();
            ops.push(CtLogOperator { sk, log_id });
        }
        ops.try_into().map_err(|_| "CT operator pair".into())
    }

    fn sign_sct(&self, tbs_der: &[u8], issuer_key_hash: &[u8; 32], timestamp_ms: u64) -> Vec<u8> {
        let len = tbs_der.len();
        let mut to_sign = Vec::with_capacity(1 + 1 + 8 + 2 + 32 + 3 + len + 2);
        to_sign.push(0x00); // sct_version = v1
        to_sign.push(0x00); // signature_type = certificate_timestamp
        to_sign.extend_from_slice(&timestamp_ms.to_be_bytes());
        to_sign.extend_from_slice(&[0x00, 0x01]); // entry_type = precert_entry
        to_sign.extend_from_slice(issuer_key_hash);
        to_sign.push(((len >> 16) & 0xff) as u8);
        to_sign.push(((len >> 8) & 0xff) as u8);
        to_sign.push((len & 0xff) as u8);
        to_sign.extend_from_slice(tbs_der);
        to_sign.extend_from_slice(&[0x00, 0x00]); // extensions length = 0

        let sig: Signature = self.sk.sign(&to_sign);
        let sig_der = sig.to_der();
        let sig_bytes = sig_der.as_bytes();

        let mut sct = Vec::with_capacity(1 + 32 + 8 + 2 + 1 + 1 + 2 + sig_bytes.len());
        sct.push(0x00); // v1
        sct.extend_from_slice(&self.log_id);
        sct.extend_from_slice(&timestamp_ms.to_be_bytes());
        sct.extend_from_slice(&[0x00, 0x00]); // extensions = empty
        sct.push(0x04); // HashAlgorithm = sha256
        sct.push(0x03); // SignatureAlgorithm = ecdsa
        sct.extend_from_slice(&(sig_bytes.len() as u16).to_be_bytes());
        sct.extend_from_slice(sig_bytes);
        sct
    }
}

// ---------------------------------------------------------------- minimal DER helpers

fn der_len(len: usize) -> Vec<u8> {
    if len < 0x80 {
        vec![len as u8]
    } else if len <= 0xff {
        vec![0x81, len as u8]
    } else if len <= 0xffff {
        vec![0x82, (len >> 8) as u8, (len & 0xff) as u8]
    } else {
        vec![
            0x83,
            ((len >> 16) & 0xff) as u8,
            ((len >> 8) & 0xff) as u8,
            (len & 0xff) as u8,
        ]
    }
}

fn der_tlv(tag: u8, content: &[u8]) -> Vec<u8> {
    let l = der_len(content.len());
    let mut out = Vec::with_capacity(1 + l.len() + content.len());
    out.push(tag);
    out.extend_from_slice(&l);
    out.extend_from_slice(content);
    out
}

/// Returns `(tag, header_len, total_len)`.
fn read_tlv(data: &[u8]) -> Result<(u8, usize, usize), String> {
    if data.len() < 2 {
        return Err("truncated DER TLV".into());
    }
    let tag = data[0];
    let b1 = data[1];
    let (hdr_len, content_len) = if b1 < 0x80 {
        (2usize, b1 as usize)
    } else {
        let n = (b1 & 0x7f) as usize;
        if n == 0 || n > 4 || data.len() < 2 + n {
            return Err("invalid DER length".into());
        }
        let mut l = 0usize;
        for &b in &data[2..2 + n] {
            l = (l << 8) | (b as usize);
        }
        (2 + n, l)
    };
    let total = hdr_len
        .checked_add(content_len)
        .ok_or_else(|| "DER length overflow".to_string())?;
    if total > data.len() {
        return Err("DER TLV exceeds buffer".into());
    }
    Ok((tag, hdr_len, total))
}

/// Takes a freshly signed leaf certificate DER (without SCTs), signs two RFC 6962
/// Precertificate SCTs over its exact `tbsCertificate` DER, injects the
/// `1.3.6.1.4.1.11129.2.4.2` extension into `tbsCertificate.extensions`, and
/// re-signs the final `tbsCertificate` with the CA key.
fn embed_scts_and_resign(
    precert_der: &[u8],
    ct_operators: &[CtLogOperator; 2],
    issuer_key_hash: &[u8; 32],
    ca_key: &CaKey,
) -> Result<Vec<u8>, String> {
    // Parse outer Certificate SEQUENCE { tbsCertificate, signatureAlgorithm, signatureValue }
    let (cert_tag, cert_hdr, cert_tot) = read_tlv(precert_der)?;
    if cert_tag != 0x30 {
        return Err("certificate is not a DER SEQUENCE".into());
    }
    let cert_body = &precert_der[cert_hdr..cert_tot];
    let (tbs_tag, tbs_hdr, tbs_tot) = read_tlv(cert_body)?;
    if tbs_tag != 0x30 {
        return Err("tbsCertificate is not a DER SEQUENCE".into());
    }
    let tbs_tlv = &cert_body[..tbs_tot];
    let rest = &cert_body[tbs_tot..];
    let (_, _, sig_alg_tot) = read_tlv(rest)?;
    let sig_alg_tlv = &rest[..sig_alg_tot];

    // Sign RFC 6962 SCTs over the precertificate tbsCertificate (backdated 24h like mockttp).
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let ts_ms = now_ms.saturating_sub(86_400_000);

    let mut sct_entries = Vec::new();
    for op in ct_operators {
        let sct = op.sign_sct(tbs_tlv, issuer_key_hash, ts_ms);
        sct_entries.extend_from_slice(&(sct.len() as u16).to_be_bytes());
        sct_entries.extend_from_slice(&sct);
    }
    let mut sct_list = Vec::with_capacity(2 + sct_entries.len());
    sct_list.extend_from_slice(&(sct_entries.len() as u16).to_be_bytes());
    sct_list.extend_from_slice(&sct_entries);

    // X.509 Extension: SEQUENCE { OID 1.3.6.1.4.1.11129.2.4.2, OCTET STRING { OCTET STRING { sct_list } } }
    let inner_octet = der_tlv(0x04, &sct_list);
    let extn_value = der_tlv(0x04, &inner_octet);
    let mut ext_body = Vec::with_capacity(OID_CT_PRECERT_SCTS_TLV.len() + extn_value.len());
    ext_body.extend_from_slice(&OID_CT_PRECERT_SCTS_TLV);
    ext_body.extend_from_slice(&extn_value);
    let sct_ext_tlv = der_tlv(0x30, &ext_body);

    // Splice sct_ext_tlv into tbsCertificate's [3] EXPLICIT SEQUENCE { extensions... }
    let tbs_content = &tbs_tlv[tbs_hdr..];
    let mut offset = 0usize;
    let mut exts_start = None;
    while offset < tbs_content.len() {
        let (tag, _, len) = read_tlv(&tbs_content[offset..])?;
        if tag == 0xA3 {
            exts_start = Some((offset, len));
            break;
        }
        offset += len;
    }
    let (a3_off, a3_len) =
        exts_start.ok_or_else(|| "tbsCertificate missing [3] extensions".to_string())?;
    let a3_tlv = &tbs_content[a3_off..a3_off + a3_len];
    let (_, a3_hdr, _) = read_tlv(a3_tlv)?;
    let exts_seq_tlv = &a3_tlv[a3_hdr..];
    let (seq_tag, seq_hdr, seq_tot) = read_tlv(exts_seq_tlv)?;
    if seq_tag != 0x30 {
        return Err("[3] extensions does not wrap a SEQUENCE".into());
    }
    let mut new_exts_body =
        Vec::with_capacity((seq_tot - seq_hdr) + sct_ext_tlv.len());
    new_exts_body.extend_from_slice(&exts_seq_tlv[seq_hdr..seq_tot]);
    new_exts_body.extend_from_slice(&sct_ext_tlv);

    let new_exts_seq = der_tlv(0x30, &new_exts_body);
    let new_a3 = der_tlv(0xA3, &new_exts_seq);

    let mut new_tbs_content =
        Vec::with_capacity(a3_off + new_a3.len() + (tbs_content.len() - a3_off - a3_len));
    new_tbs_content.extend_from_slice(&tbs_content[..a3_off]);
    new_tbs_content.extend_from_slice(&new_a3);
    new_tbs_content.extend_from_slice(&tbs_content[a3_off + a3_len..]);

    let new_tbs_tlv = der_tlv(0x30, &new_tbs_content);
    let sig_bytes = ca_key.sign_raw(&new_tbs_tlv)?;

    let mut bit_string_body = Vec::with_capacity(1 + sig_bytes.len());
    bit_string_body.push(0x00); // 0 unused bits
    bit_string_body.extend_from_slice(&sig_bytes);
    let sig_bit_string = der_tlv(0x03, &bit_string_body);

    let mut final_cert_body =
        Vec::with_capacity(new_tbs_tlv.len() + sig_alg_tlv.len() + sig_bit_string.len());
    final_cert_body.extend_from_slice(&new_tbs_tlv);
    final_cert_body.extend_from_slice(sig_alg_tlv);
    final_cert_body.extend_from_slice(&sig_bit_string);

    Ok(der_tlv(0x30, &final_cert_body))
}

fn key_id(k: &impl PublicKeyData) -> Vec<u8> {
    let spki = k.subject_public_key_info();
    sha2::Sha256::digest(&spki)[..20].to_vec()
}

fn random_serial() -> rcgen::SerialNumber {
    let mut serial = [0u8; 16];
    let _ = getrandom::fill(&mut serial);
    serial[0] &= 0x7f; // keep it positive
    serial[0] |= 0x01; // and non-zero
    rcgen::SerialNumber::from_slice(&serial)
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    let s = s.trim();
    if s.len() % 2 != 0 {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok())
        .collect()
}

/// Regenerate / refuse a CA with less than this left, same margin as HTTP Toolkit (index.js).
const CA_MIN_LIFETIME_SECS: i64 = 48 * 60 * 60;

/// `notAfter` of a DER certificate as Unix seconds.
pub fn cert_not_after(der: &[u8]) -> Option<i64> {
    let (_, x) = x509_parser::parse_x509_certificate(der).ok()?;
    Some(x.validity().not_after.timestamp())
}

fn expires_soon(der: &[u8]) -> bool {
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    cert_not_after(der).map_or(true, |t| t - now < CA_MIN_LIFETIME_SECS)
}

pub fn format_unix_date(t: i64) -> String {
    time::OffsetDateTime::from_unix_timestamp(t)
        .map(|d| format!("{:04}-{:02}-{:02}", d.year(), u8::from(d.month()), d.day()))
        .unwrap_or_else(|_| "unknown date".into())
}

pub struct Ca {
    pub cert_pem: String,
    /// Expiry as Unix seconds.
    pub not_after: i64,
    pub cert_der: CertificateDer<'static>,
    pub cert_path: PathBuf,
    pub fingerprint: String,
    pub spki_fingerprint: String,
    pub is_custom: bool,
    params: CertificateParams,
    key: CaKey,
    leaf_key: RsaLeafKey,
    leaf_signing_key: Arc<dyn rustls::sign::SigningKey>,
    ct_operators: [CtLogOperator; 2],
    issuer_key_hash: [u8; 32],
    cert_cache: Mutex<HashMap<String, Arc<CertifiedKey>>>,
}

fn issuer_params_from_der(
    cert_der: &[u8],
    ca_key: &CaKey,
) -> Result<(CertificateParams, Vec<u8>), String> {
    use x509_parser::der_parser::asn1_rs::Tag;
    use x509_parser::extensions::ParsedExtension;
    use x509_parser::oid_registry;
    let (_, x509) = x509_parser::parse_x509_certificate(cert_der)
        .map_err(|e| format!("parsing X.509 CA cert: {e}"))?;
    let ca_spki_der = x509.public_key().raw.to_vec();
    let mut p = CertificateParams::default();
    let mut dn = DistinguishedName::new();
    for rdn in x509.subject().iter() {
        for attr in rdn.iter() {
            let Ok(val) = attr.as_str() else { continue };
            let oid = attr.attr_type();
            let dn_type = if *oid == oid_registry::OID_X509_COMMON_NAME {
                DnType::CommonName
            } else if *oid == oid_registry::OID_X509_ORGANIZATION_NAME {
                DnType::OrganizationName
            } else if *oid == oid_registry::OID_X509_ORGANIZATIONAL_UNIT {
                DnType::OrganizationalUnitName
            } else if *oid == oid_registry::OID_X509_COUNTRY_NAME {
                DnType::CountryName
            } else if *oid == oid_registry::OID_X509_STATE_OR_PROVINCE_NAME {
                DnType::StateOrProvinceName
            } else if *oid == oid_registry::OID_X509_LOCALITY_NAME {
                DnType::LocalityName
            } else {
                continue;
            };
            // Preserve the exact ASN.1 string tag (PrintableString vs UTF8String vs IA5String)
            // so the leaf cert's Issuer DER hash matches the CA's Subject DER hash byte-for-byte
            // (required by Android Conscrypt/BoringSSL trust store lookups).
            let dn_val = match attr.attr_value().tag() {
                Tag::PrintableString => rcgen::string::PrintableString::try_from(val)
                    .map(rcgen::DnValue::PrintableString)
                    .unwrap_or_else(|_| rcgen::DnValue::Utf8String(val.to_string())),
                Tag::Ia5String => rcgen::string::Ia5String::try_from(val)
                    .map(rcgen::DnValue::Ia5String)
                    .unwrap_or_else(|_| rcgen::DnValue::Utf8String(val.to_string())),
                _ => rcgen::DnValue::Utf8String(val.to_string()),
            };
            dn.push(dn_type, dn_val);
        }
    }
    p.distinguished_name = dn;
    p.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    p.key_usages = vec![
        KeyUsagePurpose::KeyCertSign,
        KeyUsagePurpose::CrlSign,
        KeyUsagePurpose::DigitalSignature,
    ];
    let mut ski: Option<Vec<u8>> = None;
    for ext in x509.extensions() {
        if let ParsedExtension::SubjectKeyIdentifier(id) = ext.parsed_extension() {
            ski = Some(id.0.to_vec());
            break;
        }
    }
    p.key_identifier_method = KeyIdMethod::PreSpecified(ski.unwrap_or_else(|| key_id(ca_key)));
    Ok((p, ca_spki_der))
}

fn ca_params(ca_key: &Key) -> CertificateParams {
    let mut p = CertificateParams::default();
    let mut dn = DistinguishedName::new();
    dn.push(DnType::CommonName, "ReqScope Local CA");
    dn.push(DnType::OrganizationName, "ReqScope (local debugging only)");
    p.distinguished_name = dn;
    p.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    p.key_usages = vec![
        KeyUsagePurpose::KeyCertSign,
        KeyUsagePurpose::CrlSign,
        KeyUsagePurpose::DigitalSignature,
    ];
    p.key_identifier_method = KeyIdMethod::PreSpecified(key_id(ca_key));
    p
}

/// Detect an already-installed local HTTP Toolkit CA (`%LOCALAPPDATA%\httptoolkit\Config\ca.pem` + `ca.key`).
pub fn find_existing_httptoolkit_ca() -> Option<(PathBuf, PathBuf)> {
    let local = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    let cfg = local.join("httptoolkit").join("Config");
    let cert = cfg.join("ca.pem");
    let key = cfg.join("ca.key");
    if cert.is_file() && key.is_file() {
        Some((cert, key))
    } else {
        None
    }
}

impl Ca {
    /// Load a custom CA certificate + private key (RSA or P-256 PEM).
    pub fn load_custom(
        cert_path: &Path,
        key_path: &Path,
        cache_dir: &Path,
    ) -> Result<Arc<Ca>, String> {
        let cert_pem = std::fs::read_to_string(cert_path)
            .map_err(|e| format!("reading CA cert {}: {e}", cert_path.display()))?;
        let key_pem = std::fs::read_to_string(key_path)
            .map_err(|e| format!("reading CA key {}: {e}", key_path.display()))?;
        let cert_der = CertificateDer::from_pem_slice(cert_pem.as_bytes())
            .map_err(|e| format!("parsing CA cert PEM: {e}"))?
            .into_owned();
        if expires_soon(cert_der.as_ref()) {
            let when = cert_not_after(cert_der.as_ref())
                .map(format_unix_date)
                .unwrap_or_else(|| "an unreadable date".into());
            return Err(format!(
                "the CA at {} expires on {when} (less than 48 hours left or already expired). Pick another CA or reset to the ReqScope CA, which renews itself.",
                cert_path.display()
            ));
        }
        let key = CaKey::from_pem(&key_pem)?;
        let (params, ca_spki_der) = issuer_params_from_der(cert_der.as_ref(), &key)?;
        Self::finish(
            cert_pem,
            cert_der,
            cert_path.to_path_buf(),
            params,
            ca_spki_der,
            key,
            cache_dir,
            true,
        )
    }

    pub fn load_or_create(
        dir: &Path,
        custom_cert: &str,
        custom_key: &str,
    ) -> Result<Arc<Ca>, String> {
        let cc = custom_cert.trim();
        let ck = custom_key.trim();
        if !cc.is_empty() && !ck.is_empty() {
            return Self::load_custom(Path::new(cc), Path::new(ck), dir);
        }

        let cert_path = dir.join("reqscope-ca.pem");
        let key_path = dir.join("reqscope-ca.key");
        let existing = (|| {
            let pem = std::fs::read_to_string(&cert_path).ok()?;
            let key_raw = std::fs::read_to_string(&key_path).ok()?;
            let key = CaKey::from_pem(&key_raw).ok()?;
            let der = CertificateDer::from_pem_slice(pem.as_bytes()).ok()?;
            if expires_soon(der.as_ref()) {
                // Expired or nearly so: fall through and mint a fresh one.
                eprintln!("ReqScope CA expires soon; generating a new one");
                return None;
            }
            Some((pem, der.into_owned(), key))
        })();
        let (cert_pem, cert_der, key) = match existing {
            Some(x) => x,
            None => {
                let (key, raw) = Key::generate()?;
                let mut params = ca_params(&key);
                let now = time::OffsetDateTime::now_utc();
                params.not_before = now - time::Duration::days(2);
                params.not_after = now + time::Duration::days(3650);
                params.serial_number = Some(random_serial());
                let cert = params
                    .self_signed(&key)
                    .map_err(|e| format!("CA certificate: {e}"))?;
                let pem = cert.pem();
                std::fs::write(&cert_path, &pem).map_err(|e| format!("saving CA: {e}"))?;
                std::fs::write(&key_path, hex(&raw)).map_err(|e| format!("saving CA key: {e}"))?;
                (pem, cert.der().clone(), CaKey::P256(key))
            }
        };
        let (params, ca_spki_der) = issuer_params_from_der(cert_der.as_ref(), &key)?;
        Self::finish(cert_pem, cert_der, cert_path, params, ca_spki_der, key, dir, false)
    }

    #[allow(clippy::too_many_arguments)]
    fn finish(
        cert_pem: String,
        cert_der: CertificateDer<'static>,
        cert_path: PathBuf,
        params: CertificateParams,
        ca_spki_der: Vec<u8>,
        key: CaKey,
        cache_dir: &Path,
        is_custom: bool,
    ) -> Result<Arc<Ca>, String> {
        let fingerprint = sha2::Sha256::digest(cert_der.as_ref())
            .iter()
            .map(|b| format!("{b:02X}"))
            .collect::<Vec<_>>()
            .join(":");
        let issuer_key_hash: [u8; 32] = sha2::Sha256::digest(&ca_spki_der).into();
        use base64::Engine;
        let spki_fingerprint = base64::engine::general_purpose::STANDARD.encode(issuer_key_hash);
        let ct_operators = CtLogOperator::derive_pair(&ca_spki_der)?;

        let leaf_key = RsaLeafKey::load_or_generate(cache_dir)?;
        let pkcs8 = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(leaf_key.pkcs8_der.clone()));
        let leaf_signing_key = rustls_rustcrypto::provider()
            .key_provider
            .load_private_key(pkcs8)
            .map_err(|e| format!("loading RSA leaf signing key: {e}"))?;

        let not_after = cert_not_after(cert_der.as_ref()).unwrap_or(0);
        Ok(Arc::new(Ca {
            cert_pem,
            not_after,
            cert_der,
            cert_path,
            fingerprint,
            spki_fingerprint,
            is_custom,
            params,
            key,
            leaf_key,
            leaf_signing_key,
            ct_operators,
            issuer_key_hash,
            cert_cache: Mutex::new(HashMap::new()),
        }))
    }

    /// Mint (or retrieve from cache) a `CertifiedKey` for `raw_host`, matching HTTP Toolkit's
    /// `mockttp` leaf cert structure (RSA-2048, DV CertificatePolicies, 2 RFC 6962 CT SCTs).
    pub fn certified_key(&self, raw_host: &str) -> Result<Arc<CertifiedKey>, String> {
        let mut host = raw_host
            .trim()
            .trim_start_matches('[')
            .trim_end_matches(']')
            .to_ascii_lowercase();
        if host.is_empty() {
            host = "localhost".into();
        }
        // Handle underscores in subdomains just like mockttp (`*.rest`).
        if host.parse::<std::net::IpAddr>().is_err() && host.contains('_') {
            if let Some((_, rest)) = host.split_once('.') {
                if rest.contains('.') && !rest.contains('_') {
                    host = format!("*.{rest}");
                }
            }
        }
        if let Some(ck) = self.cert_cache.lock().unwrap().get(&host) {
            return Ok(ck.clone());
        }

        let mut p = CertificateParams::new(vec![host.clone()]).map_err(|e| e.to_string())?;
        let mut dn = DistinguishedName::new();
        if let Ok(country) = rcgen::string::PrintableString::try_from("XX") {
            dn.push(DnType::CountryName, rcgen::DnValue::PrintableString(country));
        }
        if !host.starts_with('*') {
            dn.push(DnType::CommonName, host.as_str());
        }
        p.distinguished_name = dn;
        p.is_ca = IsCa::ExplicitNoCa;
        p.extended_key_usages = vec![
            ExtendedKeyUsagePurpose::ServerAuth,
            ExtendedKeyUsagePurpose::ClientAuth,
        ];
        // RSA-2048 leaf key: digitalSignature + keyEncipherment (matches mockttp).
        p.key_usages = vec![
            KeyUsagePurpose::DigitalSignature,
            KeyUsagePurpose::KeyEncipherment,
        ];
        p.use_authority_key_identifier_extension = true;
        p.key_identifier_method = KeyIdMethod::PreSpecified(key_id(&self.leaf_key));

        // CertificatePolicies (OID 2.5.29.32): Domain Validated (2.23.140.1.2.1), matching mockttp.
        let dv_policy = CustomExtension::from_oid_content(
            &[2, 5, 29, 32],
            vec![
                0x30, 0x0a, 0x30, 0x08, 0x06, 0x06, 0x67, 0x81, 0x0c, 0x01, 0x02, 0x01,
            ],
        );
        p.custom_extensions.push(dv_policy);

        let now = time::OffsetDateTime::now_utc();
        let not_before = now - time::Duration::days(1);
        p.not_before = not_before;
        p.not_after = not_before + time::Duration::days(45);
        p.serial_number = Some(random_serial());

        let issuer = Issuer::from_params(&self.params, &self.key);
        let precert = p
            .signed_by(&self.leaf_key, &issuer)
            .map_err(|e| format!("certificate for {host}: {e}"))?;

        let final_leaf_der = embed_scts_and_resign(
            precert.der().as_ref(),
            &self.ct_operators,
            &self.issuer_key_hash,
            &self.key,
        )?;

        let ck = Arc::new(CertifiedKey::new(
            vec![CertificateDer::from(final_leaf_der), self.cert_der.clone()],
            self.leaf_signing_key.clone(),
        ));
        self.cert_cache.lock().unwrap().insert(host, ck.clone());
        Ok(ck)
    }

    /// Build a `rustls::ServerConfig` that dynamically resolves leaf certificates from
    /// TLS ClientHello SNI (falling back to the HTTP CONNECT target `fallback_host`).
    pub fn server_config_for(
        self: &Arc<Self>,
        fallback_host: &str,
    ) -> Result<Arc<rustls::ServerConfig>, String> {
        let resolver = Arc::new(DynamicCertResolver {
            ca: Arc::clone(self),
            fallback_host: fallback_host.to_string(),
        });
        let mut cfg = rustls::ServerConfig::builder_with_provider(Arc::new(
            rustls_rustcrypto::provider(),
        ))
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .with_no_client_auth()
        .with_cert_resolver(resolver);
        cfg.alpn_protocols = vec![b"http/1.1".to_vec()];
        Ok(Arc::new(cfg))
    }
}

struct DynamicCertResolver {
    ca: Arc<Ca>,
    fallback_host: String,
}

impl std::fmt::Debug for DynamicCertResolver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DynamicCertResolver")
            .field("fallback_host", &self.fallback_host)
            .finish()
    }
}

impl ResolvesServerCert for DynamicCertResolver {
    fn resolve(&self, client_hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        let target = client_hello
            .server_name()
            .filter(|s| !s.is_empty())
            .unwrap_or(&self.fallback_host);
        self.ca.certified_key(target).ok()
    }
}

// ---------------------------------------------------------------- client side

#[derive(Debug)]
struct AcceptAnything(Arc<rustls::crypto::CryptoProvider>);

impl rustls::client::danger::ServerCertVerifier for AcceptAnything {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &rustls::pki_types::ServerName<'_>,
        _ocsp_response: &[u8],
        _now: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }
    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }
    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

/// (checked, unchecked) TLS client settings for connecting to real servers.
pub fn client_configs() -> (Arc<rustls::ClientConfig>, Arc<rustls::ClientConfig>) {
    let provider = Arc::new(rustls_rustcrypto::provider());
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let mut secure = rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .expect("tls versions")
        .with_root_certificates(roots)
        .with_no_client_auth();
    secure.alpn_protocols = vec![b"http/1.1".to_vec()];
    let mut insecure = rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .expect("tls versions")
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(AcceptAnything(provider)))
        .with_no_client_auth();
    insecure.alpn_protocols = vec![b"http/1.1".to_vec()];
    (Arc::new(secure), Arc::new(insecure))
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine;

    #[test]
    fn ct_operators_and_sct_embedding_work() {
        let tmp = std::env::temp_dir().join(format!("reqscope-ct-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&tmp);
        // If local HTTP Toolkit CA exists, also assert exact CT log IDs match mockttp!
        if let Some((cert, key)) = find_existing_httptoolkit_ca() {
            let ca = Ca::load_custom(&cert, &key, &tmp).expect("load HTTP Toolkit CA");
            assert_eq!(
                ca.spki_fingerprint,
                "UNcaY06nasozXefk36g5gTTtNs5Bs9SYBF7ihhkELCY="
            );
            let log1 = base64::engine::general_purpose::STANDARD.encode(ca.ct_operators[0].log_id);
            let log2 = base64::engine::general_purpose::STANDARD.encode(ca.ct_operators[1].log_id);
            assert_eq!(log1, "spEkm6/226ukZgY1dtscJFXSE8XJykcomlnURr9OzCs=");
            assert_eq!(log2, "fiIWQQyDWCsJv/GFaTapk+OwkE83ZlSdKenEaoPTYlQ=");

            let ck = ca.certified_key("map.bpkp.go.id").expect("mint leaf cert");
            let leaf_der = ck.cert[0].as_ref();
            let (_, x509) = x509_parser::parse_x509_certificate(leaf_der).expect("parse leaf");
            let has_sct = x509
                .extensions()
                .iter()
                .any(|e| e.oid.to_id_string() == "1.3.6.1.4.1.11129.2.4.2");
            let has_dv_policy = x509
                .extensions()
                .iter()
                .any(|e| e.oid.to_id_string() == "2.5.29.32");
            assert!(has_sct, "leaf cert must contain CT Precertificate SCTs");
            assert!(has_dv_policy, "leaf cert must contain CertificatePolicies");
        }
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
