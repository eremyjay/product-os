//! Provision and manage named secrets without printing their values.
use product_os_secret_store::{Secret, SecretPolicy, SecretStore};
use rand::{rngs::OsRng, RngCore};
use std::{path::Path, time::Duration};

fn seconds(value: &str) -> Result<Option<u64>, Box<dyn std::error::Error>> {
    if value == "none" {
        Ok(None)
    } else {
        Ok(Some(value.parse()?))
    }
}
fn run() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let [config, action, rest @ ..] = args.as_slice() else {
        return Err("Usage: product-os-secret-store CONFIG COMMAND [arguments]; see README".into());
    };
    if action == "init-hardware" && rest.is_empty() {
        SecretStore::initialize_hardware(Path::new(config))?;
        println!("Done");
        return Ok(());
    }
    let store = SecretStore::open(Path::new(config))?;
    match (action.as_str(), rest) {
        ("adopt", [name]) => store.adopt(name)?,
        ("check", [name]) => {
            store.get(name)?;
        }
        ("delete", [name, flag]) if flag == "--confirm" => store.delete(name)?,
        ("put-file", [name, path]) | ("put-file", [name, path, _]) => {
            if rest.len() == 3 && rest[2] != "--replace" {
                return Err("Expected --replace".into());
            }
            let secret = Secret::from_private_file(Path::new(path))?;
            if rest.len() == 3 {
                store.put(name, &secret)?;
            } else {
                store.put_new(name, &secret)?;
            }
        }
        ("generate-token", [name]) | ("generate-token", [name, _]) => {
            if rest.len() == 2 && rest[1] != "--replace" {
                return Err("Expected --replace".into());
            }
            let mut bytes = [0u8; 32];
            OsRng.fill_bytes(&mut bytes);
            let token = bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
            let secret = Secret::new(token.into_bytes());
            if rest.len() == 2 {
                store.put(name, &secret)?;
            } else {
                store.put_new(name, &secret)?;
            }
        }
        ("recover", []) => {
            println!("Reconciled {} entries", store.recover()?);
            return Ok(());
        }
        ("list", []) => {
            for meta in store.list()? {
                println!("{}", serde_json::to_string(&meta)?);
            }
            return Ok(());
        }
        ("rollback", [name, version, flag]) if flag == "--confirm" => {
            store.rollback(name, version.parse()?)?
        }
        ("policy", [name, ttl, rotation]) => {
            let rotation_seconds = seconds(rotation)?;
            if rotation_seconds.is_some() {
                return Err("Use --generate-token to authorize automatic token replacement".into());
            }
            store.set_policy(
                name,
                SecretPolicy {
                    ttl_seconds: seconds(ttl)?,
                    ..Default::default()
                },
            )?;
        }
        ("policy", [name, ttl, rotation, flag]) if flag == "--generate-token" => {
            store.set_policy(
                name,
                SecretPolicy {
                    ttl_seconds: seconds(ttl)?,
                    rotation_seconds: seconds(rotation)?,
                    generate_token: true,
                    ..Default::default()
                },
            )?;
        }
        ("policy-issuer", [name, ttl, rotation, executable, flag]) if flag == "--confirm" => {
            store.set_policy(
                name,
                SecretPolicy {
                    ttl_seconds: seconds(ttl)?,
                    rotation_seconds: seconds(rotation)?,
                    issuer: Some(std::path::PathBuf::from(executable)),
                    ..Default::default()
                },
            )?;
        }
        ("rotate-due", []) => {
            println!("Rotated {} tokens", store.rotate_due()?.len());
            return Ok(());
        }
        ("watch-rotation", [interval]) => {
            let interval: u64 = interval.parse()?;
            if interval == 0 {
                return Err("Interval must be positive".into());
            }
            loop {
                if let Err(error) = store.rotate_due() {
                    eprintln!("Rotation failed: {error}");
                }
                std::thread::sleep(Duration::from_secs(interval));
            }
        }
        _ => return Err("Invalid command arguments; see README".into()),
    }
    println!("Done");
    Ok(())
}
fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
