//! Decision interface for the ICL layer: the ops a gate may call over the
//! AGIOS wire protocol, and the daemon entry point that serves them. The
//! capital ledger lives in this process and changes only through the
//! lifecycle ops, which are the ledger's audited transitions.
//!
//! `Uuid` values travel as hyphenated strings and `DateTime<Utc>` values as
//! RFC 3339 strings.

use chrono::{DateTime, SecondsFormat, Utc};
use uuid::Uuid;

use crate::agios_wire::{self, decode, wire_struct, FromWire, ToWire, Value, WireSchema};
use crate::{CapitalProof, CapitalProofGenerator, DepreciationMethod, IntelligenceCapitalLedger, IntelligenceCapitalLifecycle};

pub const LAYER: &str = env!("CARGO_PKG_NAME");

impl ToWire for Uuid {
    fn to_wire(&self) -> Value {
        Value::Str(self.to_string())
    }
}

impl FromWire for Uuid {
    fn from_wire(v: &Value) -> Result<Self, String> {
        let text = String::from_wire(v)?;
        Uuid::parse_str(&text).map_err(|e| format!("invalid uuid `{}`: {}", text, e))
    }
}

impl ToWire for DateTime<Utc> {
    fn to_wire(&self) -> Value {
        Value::Str(self.to_rfc3339_opts(SecondsFormat::AutoSi, true))
    }
}

impl FromWire for DateTime<Utc> {
    fn from_wire(v: &Value) -> Result<Self, String> {
        let text = String::from_wire(v)?;
        DateTime::parse_from_rfc3339(&text)
            .map(|t| t.with_timezone(&Utc))
            .map_err(|e| format!("invalid RFC 3339 time `{}`: {}", text, e))
    }
}

/// Request body for `capitalize`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CapitalizeRequest {
    pub asset_id: Uuid,
    pub owner: String,
    pub initial_value: f64,
    pub depreciation_method: DepreciationMethod,
    pub useful_life_months: i32,
}
wire_struct!(CapitalizeRequest {
    asset_id: Uuid,
    owner: String,
    initial_value: f64,
    depreciation_method: DepreciationMethod,
    useful_life_months: i32,
});

/// Request body for `allocate`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct AllocateRequest {
    pub asset_id: Uuid,
    pub target_owner: String,
}
wire_struct!(AllocateRequest { asset_id: Uuid, target_owner: String });

/// Request body for `utilize`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct UtilizeRequest {
    pub asset_id: Uuid,
    pub amount: f64,
}
wire_struct!(UtilizeRequest { asset_id: Uuid, amount: f64 });

/// Request body for `depreciate`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DepreciateRequest {
    pub asset_id: Uuid,
    pub start_date: DateTime<Utc>,
    pub end_date: DateTime<Utc>,
    pub salvage_value: f64,
    pub rate_multiplier: f64,
}
wire_struct!(DepreciateRequest {
    asset_id: Uuid,
    start_date: DateTime<Utc>,
    end_date: DateTime<Utc>,
    salvage_value: f64,
    rate_multiplier: f64,
});

/// Request body for the ops that name one asset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AssetRef {
    pub asset_id: Uuid,
}
wire_struct!(AssetRef { asset_id: Uuid });

/// Request body for `generate_proof`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProofRequest {
    pub asset_id: Uuid,
    pub event_id: Option<Uuid>,
}
wire_struct!(ProofRequest { asset_id: Uuid, event_id: Option<Uuid> });

/// Request body for `export_audit_trail`: "json" or "csv".
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ExportRequest {
    pub format: String,
}
wire_struct!(ExportRequest { format: String });

const OPS: &[(&str, &str, &str)] = &[
    ("describe", "null", "description"),
    ("capitalize", "CapitalizeRequest", "IntelligenceAsset"),
    ("allocate", "AllocateRequest", "CapitalEvent"),
    ("utilize", "UtilizeRequest", "CapitalEvent"),
    ("depreciate", "DepreciateRequest", "CapitalEvent"),
    ("retire", "AssetRef", "CapitalEvent"),
    ("asset", "AssetRef", "Option<IntelligenceAsset>"),
    ("asset_events", "AssetRef", "Vec<CapitalEvent>"),
    ("asset_summary", "AssetRef", "serde_json::Value"),
    ("generate_proof", "ProofRequest", "CapitalProof"),
    ("verify_proof", "CapitalProof", "bool"),
    ("verify_journal_balance", "null", "bool"),
    ("export_audit_trail", "ExportRequest", "String"),
];

/// What the protocol enforces for this layer: it keeps state between
/// calls, so every request must name the epoch it was made for.
const RULES: agios_wire::Rules = agios_wire::Rules {
    verdicts: &[],
    epoch_bound: true,
};

pub(crate) struct State {
    ledger: IntelligenceCapitalLedger,
}

impl State {
    pub(crate) fn new() -> Self {
        Self { ledger: IntelligenceCapitalLedger::new() }
    }
}

fn text<T>(result: crate::IclResult<T>) -> Result<T, String> {
    result.map_err(|e| e.to_string())
}

pub(crate) fn handle(state: &mut State, op: &str, request: &Value) -> Result<Value, String> {
    let ledger = &mut state.ledger;
    match op {
        "describe" => {
            decode::<()>(op, request)?;
            let mut schemas = crate::wire_impls::wire_schemas();
            schemas.push(CapitalizeRequest::wire_schema());
            schemas.push(AllocateRequest::wire_schema());
            schemas.push(UtilizeRequest::wire_schema());
            schemas.push(DepreciateRequest::wire_schema());
            schemas.push(AssetRef::wire_schema());
            schemas.push(ProofRequest::wire_schema());
            schemas.push(ExportRequest::wire_schema());
            schemas.extend(crate::agios_wire_json::json_schemas());
            schemas.push("type uuid::Uuid = string (hyphenated)".to_string());
            schemas.push("type DateTime<Utc> = string (RFC 3339)".to_string());
            Ok(agios_wire::describe(LAYER, OPS, schemas))
        }
        "capitalize" => {
            let r: CapitalizeRequest = decode(op, request)?;
            let mut lifecycle = IntelligenceCapitalLifecycle::new(ledger);
            text(lifecycle.capitalize(r.asset_id, r.owner, r.initial_value, r.depreciation_method, r.useful_life_months))
                .map(|asset| asset.to_wire())
        }
        "allocate" => {
            let r: AllocateRequest = decode(op, request)?;
            text(IntelligenceCapitalLifecycle::new(ledger).allocate(r.asset_id, r.target_owner)).map(|e| e.to_wire())
        }
        "utilize" => {
            let r: UtilizeRequest = decode(op, request)?;
            text(IntelligenceCapitalLifecycle::new(ledger).utilize(r.asset_id, r.amount)).map(|e| e.to_wire())
        }
        "depreciate" => {
            let r: DepreciateRequest = decode(op, request)?;
            let mut lifecycle = IntelligenceCapitalLifecycle::new(ledger);
            text(lifecycle.depreciate(r.asset_id, r.start_date, r.end_date, r.salvage_value, r.rate_multiplier))
                .map(|e| e.to_wire())
        }
        "retire" => {
            let r: AssetRef = decode(op, request)?;
            text(IntelligenceCapitalLifecycle::new(ledger).retire(r.asset_id)).map(|e| e.to_wire())
        }
        "asset" => {
            let r: AssetRef = decode(op, request)?;
            Ok(ledger.get_asset(r.asset_id).to_wire())
        }
        "asset_events" => {
            let r: AssetRef = decode(op, request)?;
            Ok(ledger.get_events_for_asset(r.asset_id).to_wire())
        }
        "asset_summary" => {
            let r: AssetRef = decode(op, request)?;
            text(IntelligenceCapitalLifecycle::new(ledger).get_asset_summary(r.asset_id)).map(|s| s.to_wire())
        }
        "generate_proof" => {
            let r: ProofRequest = decode(op, request)?;
            text(ledger.generate_proof(r.asset_id, r.event_id)).map(|p| p.to_wire())
        }
        "verify_proof" => {
            let proof: CapitalProof = decode(op, request)?;
            Ok(CapitalProofGenerator::new(ledger).verify_proof(&proof).to_wire())
        }
        "verify_journal_balance" => {
            decode::<()>(op, request)?;
            Ok(ledger.verify_journal_balance().to_wire())
        }
        "export_audit_trail" => {
            let r: ExportRequest = decode(op, request)?;
            text(ledger.export_audit_trail(&r.format)).map(|s| s.to_wire())
        }
        _ => Err(format!("unknown op `{}`", op)),
    }
}

/// Runs the layer process. With AGIOS_GATE_TOKEN set it serves decisions on
/// a loopback endpoint announced to aigosd; without it no interface starts.
pub fn run() -> ! {
    println!("{} layer running...", LAYER);
    match agios_wire::token_from_env() {
        Some(token) => {
            let mut state = State::new();
            if let Err(error) = agios_wire::serve_rules(LAYER, token, RULES, move |op, request| handle(&mut state, op, request)) {
                // serve() retries its listener; it never ends while the layer can serve.
                eprintln!("{} decision interface stopped: {}", LAYER, error);
            }
        }
        None => eprintln!(
            "{} decision interface disabled: {} must hold at least {} bytes",
            LAYER,
            agios_wire::TOKEN_ENV,
            agios_wire::MIN_TOKEN_BYTES
        ),
    }
    loop {
        std::thread::sleep(std::time::Duration::from_secs(3600));
    }
}

#[cfg(test)]
mod interface_tests {
    use super::*;
    use crate::agios_wire::{call, obj, parse, serve_on, to_json};
    use std::net::TcpListener;

    const TOKEN: &[u8] = b"pilot-token-0123456789abcdefghijkl";
    const ASSET: &str = "6f1c2a4e-8d3b-4c5a-9e7f-0a1b2c3d4e5f";

    fn capitalize(asset: &str, value: &str) -> Value {
        parse(&format!(
            r#"{{"asset_id":"{}","owner":"research","initial_value":{},"depreciation_method":"Linear","useful_life_months":24}}"#,
            asset, value
        ))
        .unwrap()
    }

    fn asset_ref(asset: &str) -> Value {
        obj(vec![("asset_id", Value::Str(asset.to_string()))])
    }

    #[test]
    fn lifecycle_ops_drive_the_audited_ledger() {
        let mut state = State::new();
        let asset = handle(&mut state, "capitalize", &capitalize(ASSET, "1000.0")).expect("capitalize");
        assert_eq!(asset.get("asset_id"), Some(&Value::Str(ASSET.to_string())));
        assert_eq!(asset.get("status"), Some(&Value::Str("Active".to_string())));
        assert!(handle(&mut state, "capitalize", &capitalize(ASSET, "5.0")).unwrap_err().contains("already exists"));

        let allocate = obj(vec![("asset_id", Value::Str(ASSET.to_string())), ("target_owner", Value::Str("ops".to_string()))]);
        let event = handle(&mut state, "allocate", &allocate).expect("allocate");
        assert_eq!(event.get("event_type"), Some(&Value::Str("allocation".to_string())));
        let utilize = parse(&format!(r#"{{"asset_id":"{}","amount":12.5}}"#, ASSET)).unwrap();
        handle(&mut state, "utilize", &utilize).expect("utilize");
        let negative = parse(&format!(r#"{{"asset_id":"{}","amount":-1.0}}"#, ASSET)).unwrap();
        assert!(handle(&mut state, "utilize", &negative).is_err());

        let stored = state.ledger.get_asset(Uuid::parse_str(ASSET).unwrap()).cloned();
        assert_eq!(handle(&mut state, "asset", &asset_ref(ASSET)), Ok(stored.to_wire()));
        assert!(matches!(handle(&mut state, "asset_events", &asset_ref(ASSET)), Ok(Value::Array(e)) if e.len() == 3));
        assert_eq!(handle(&mut state, "verify_journal_balance", &Value::Null), Ok(Value::Bool(true)));

        let proof = handle(&mut state, "generate_proof", &obj(vec![("asset_id", Value::Str(ASSET.to_string())), ("event_id", Value::Null)]))
            .expect("proof");
        assert_eq!(handle(&mut state, "verify_proof", &proof), Ok(Value::Bool(true)));
        let forged = parse(&to_json(&proof).replace("\"origin\":\"ICL\"", "\"origin\":\"XYZ\"")).unwrap();
        assert_eq!(handle(&mut state, "verify_proof", &forged), Ok(Value::Bool(false)));

        handle(&mut state, "retire", &asset_ref(ASSET)).expect("retire");
        assert!(handle(&mut state, "utilize", &utilize).unwrap_err().contains("retired"));
        let csv = handle(&mut state, "export_audit_trail", &obj(vec![("format", Value::Str("csv".to_string()))])).unwrap();
        assert!(csv.as_str().unwrap().starts_with("entry_id,event_id,asset_id,timestamp,amount,description\n"));
        assert!(handle(&mut state, "export_audit_trail", &obj(vec![("format", Value::Str("xml".to_string()))])).is_err());
    }

    #[test]
    fn wire_times_and_ids_are_strict_and_exact() {
        let t: DateTime<Utc> = DateTime::parse_from_rfc3339("2026-11-28T12:34:56.123456789Z").unwrap().with_timezone(&Utc);
        assert_eq!(t.to_wire(), Value::Str("2026-11-28T12:34:56.123456789Z".to_string()));
        assert_eq!(DateTime::<Utc>::from_wire(&t.to_wire()), Ok(t));
        let offset = DateTime::<Utc>::from_wire(&Value::Str("2026-11-28T07:34:56-05:00".to_string())).unwrap();
        assert_eq!(offset.to_wire(), Value::Str("2026-11-28T12:34:56Z".to_string()));
        assert!(DateTime::<Utc>::from_wire(&Value::Str("yesterday".to_string())).is_err());
        assert!(Uuid::from_wire(&Value::Str("not-a-uuid".to_string())).is_err());

        let mut state = State::new();
        assert!(handle(&mut state, "capitalize", &capitalize("nope", "1.0")).unwrap_err().contains("invalid uuid"));
        assert!(handle(&mut state, "mint", &Value::Null).unwrap_err().contains("unknown op"));
        let extra = parse(&format!(r#"{{"asset_id":"{}","override":true}}"#, ASSET)).unwrap();
        assert!(handle(&mut state, "retire", &extra).unwrap_err().contains("unknown field `override`"));
    }

    #[test]
    fn describe_lists_ops_and_wire_types() {
        let out = handle(&mut State::new(), "describe", &Value::Null).expect("describe");
        assert_eq!(out.get("layer"), Some(&Value::Str("icl".to_string())));
        let text = to_json(&out);
        assert!(text.contains("struct crate::core::types::CapitalEvent") && text.contains("type DateTime<Utc> = string (RFC 3339)"));
    }

    #[test]
    fn network_round_trip_through_the_decision_interface() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind");
        let addr = listener.local_addr().expect("addr").to_string();
        let mut state = State::new();
        std::thread::spawn(move || {
            serve_on(listener, LAYER, TOKEN.to_vec(), "test".to_string(), move |op, r| handle(&mut state, op, r))
        });
        let asset = call(&addr, LAYER, TOKEN, "capitalize", &capitalize(ASSET, "250.0")).expect("capitalize").result;
        assert_eq!(asset.get("initial_value"), Some(&Value::Number("250.0".to_string())));
        let balanced = call(&addr, LAYER, TOKEN, "verify_journal_balance", &Value::Null).expect("balance").result;
        assert_eq!(balanced, Value::Bool(true));
        let forged = call(&addr, LAYER, b"wrong-token-wrong-token-wrong-token!", "retire", &asset_ref(ASSET));
        assert!(forged.unwrap_err().contains("unauthenticated"));
    }
}

#[cfg(test)]
mod rules_tests {
    use super::{LAYER, OPS, RULES};
    use crate::agios_wire::{call, call_in, describe, serve_on_rules, Value};
    use std::net::TcpListener;

    const TOKEN: &[u8] = b"pilot-token-0123456789abcdefghijkl";

    #[test]
    fn the_protocol_applies_this_layers_rules() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind");
        let addr = listener.local_addr().expect("addr").to_string();
        std::thread::spawn(move || {
            serve_on_rules(listener, LAYER, TOKEN.to_vec(), "epoch-a".to_string(), RULES, |op, _| match op {
                "describe" => Ok(describe(LAYER, OPS, Vec::new())),
                _ => Err(format!("unknown op `{}`", op)),
            })
        });
        let described = call(&addr, LAYER, TOKEN, "describe", &Value::Null).expect("describe").result;
        // Every decision op is one of the layer's ops, and describe lists it.
        for (op, _, _) in RULES.verdicts {
            assert!(OPS.iter().any(|(name, _, _)| name == op), "{} is not an op", op);
            assert!(described.get("verdicts").and_then(|v| v.get(op)).is_some(), "describe omits {}", op);
        }
        // The layer keeps state between calls: a request must name the epoch
        // it was made for, and one made for an earlier instance is refused.
        assert_eq!(described.get("epoch_bound"), Some(&Value::Bool(true)));
        let unnamed = call(&addr, LAYER, TOKEN, "no_such_op", &Value::Null).unwrap_err();
        assert!(unnamed.starts_with("epoch required"), "{}", unnamed);
        let stale = call_in(&addr, LAYER, TOKEN, "no_such_op", &Value::Null, "epoch-0").unwrap_err();
        assert!(stale.starts_with("layer restarted"), "{}", stale);
        let named = call_in(&addr, LAYER, TOKEN, "no_such_op", &Value::Null, "epoch-a").unwrap_err();
        assert!(named.contains("unknown op"), "{}", named);
    }
}
