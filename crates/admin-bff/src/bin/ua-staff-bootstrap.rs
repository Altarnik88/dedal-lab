//! Create the first owner on this machine. There is no web route for this.

use admin_bff::{bootstrap_owner, issue_owner_link, migrate, parse_factor_key, BootstrapError};
use sqlx::postgres::PgPoolOptions;
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;

fn main() {
    let mut args = std::env::args().skip(1).peekable();
    if args.peek().map(String::as_str) == Some("link-owner") {
        args.next();
        link_owner(args);
        return;
    }
    let mut login = None;
    let mut password_file = None;
    let mut sink_dir = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--login" => login = args.next(),
            "--password-file" => password_file = args.next(),
            "--sink-dir" => sink_dir = args.next(),
            "--help" | "-h" => {
                println!(
                    "usage: ua-staff-bootstrap --login NAME --password-file PATH --sink-dir PATH"
                );
                return;
            }
            _ => {
                eprintln!(
                    "usage: ua-staff-bootstrap --login NAME --password-file PATH --sink-dir PATH"
                );
                std::process::exit(1);
            }
        }
    }
    let (Some(login), Some(password_file), Some(sink_dir)) = (login, password_file, sink_dir)
    else {
        eprintln!("usage: ua-staff-bootstrap --login NAME --password-file PATH --sink-dir PATH");
        std::process::exit(1);
    };
    let factor_key = match std::env::var("UA_FACTOR_KEY") {
        Ok(value) => value,
        Err(_) => {
            eprintln!("UA_FACTOR_KEY is required");
            std::process::exit(1);
        }
    };
    let Some(factor_key) = parse_factor_key(&factor_key) else {
        eprintln!("UA_FACTOR_KEY must be 32 bytes of hex");
        std::process::exit(1);
    };
    let password = match read_password(&password_file) {
        Ok(password) => password,
        Err(message) => {
            eprintln!("{message}");
            std::process::exit(1);
        }
    };
    let database_url = std::env::var("UA_DATABASE_URL")
        .unwrap_or_else(|_| "postgres://ubuntu@localhost/ua_admin?host=/var/run/postgresql".into());
    let result = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime")
        .block_on(async {
            let pool = PgPoolOptions::new()
                .max_connections(2)
                .connect(&database_url)
                .await
                .map_err(|_| BootstrapError::Unavailable)?;
            migrate(&pool)
                .await
                .map_err(|_| BootstrapError::Unavailable)?;
            bootstrap_owner(&pool, &factor_key, &login, &password).await
        });
    match result {
        Ok(material) => {
            if write_secret(&sink_dir, "otpauth.txt", &material.otpauth_uri).is_err()
                || write_secret(
                    &sink_dir,
                    "recovery.txt",
                    &material.recovery_codes.join("\n"),
                )
                .is_err()
            {
                eprintln!("the owner sink could not be written");
                std::process::exit(1);
            }
            println!("staff bootstrap created");
            println!("login={login}");
            println!("otpauth_file={sink_dir}/otpauth.txt");
            println!("recovery_file={sink_dir}/recovery.txt");
        }
        Err(BootstrapError::AlreadyExists) => {
            eprintln!("an owner already exists");
            std::process::exit(2);
        }
        Err(BootstrapError::InvalidLogin) => {
            eprintln!("login must be 3 to 32 lowercase letters, digits, or hyphens");
            std::process::exit(1);
        }
        Err(BootstrapError::InvalidPassword) => {
            eprintln!("password must be 12 to 128 characters");
            std::process::exit(1);
        }
        Err(BootstrapError::Unavailable) => {
            eprintln!("bootstrap did not complete");
            std::process::exit(1);
        }
        Err(BootstrapError::InvalidProvider) | Err(BootstrapError::OwnerMissing) => {
            eprintln!("bootstrap did not complete");
            std::process::exit(1);
        }
    }
}

fn link_owner(mut args: impl Iterator<Item = String>) {
    let mut provider = None;
    let mut sink_dir = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--provider" => provider = args.next(),
            "--sink-dir" => sink_dir = args.next(),
            _ => {
                eprintln!(
                    "usage: ua-staff-bootstrap link-owner --provider yandex|google --sink-dir PATH"
                );
                std::process::exit(1);
            }
        }
    }
    let (Some(provider), Some(sink_dir)) = (provider, sink_dir) else {
        eprintln!("usage: ua-staff-bootstrap link-owner --provider yandex|google --sink-dir PATH");
        std::process::exit(1);
    };
    if provider != "yandex" && provider != "google" {
        eprintln!("provider must be yandex or google");
        std::process::exit(1);
    }
    let factor_key = match std::env::var("UA_FACTOR_KEY") {
        Ok(value) => value,
        Err(_) => {
            eprintln!("UA_FACTOR_KEY is required");
            std::process::exit(1);
        }
    };
    let Some(factor_key) = parse_factor_key(&factor_key) else {
        eprintln!("UA_FACTOR_KEY must be 32 bytes of hex");
        std::process::exit(1);
    };
    let database_url = std::env::var("UA_DATABASE_URL")
        .unwrap_or_else(|_| "postgres://ubuntu@localhost/ua_admin?host=/var/run/postgresql".into());
    let result = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime")
        .block_on(async {
            let pool = sqlx::postgres::PgPoolOptions::new()
                .max_connections(2)
                .connect(&database_url)
                .await
                .map_err(|_| BootstrapError::Unavailable)?;
            migrate(&pool)
                .await
                .map_err(|_| BootstrapError::Unavailable)?;
            issue_owner_link(&pool, &factor_key, &provider).await
        });
    match result {
        Ok(material) => {
            if write_secret(&sink_dir, "owner-link.txt", &material.token).is_err() {
                eprintln!("the owner sink could not be written");
                std::process::exit(1);
            }
            println!("owner link created");
            println!("provider={}", material.provider);
            println!("expires_at={}", material.expires_at);
            println!("token_file={sink_dir}/owner-link.txt");
        }
        Err(BootstrapError::OwnerMissing) => {
            eprintln!("an owner does not exist");
            std::process::exit(2);
        }
        Err(BootstrapError::InvalidProvider) => {
            eprintln!("provider must be yandex or google");
            std::process::exit(1);
        }
        Err(_) => {
            eprintln!("owner link did not complete");
            std::process::exit(1);
        }
    }
}

fn read_password(path: &str) -> Result<String, &'static str> {
    let meta = std::fs::metadata(path).map_err(|_| "password file is not readable")?;
    if meta.permissions().mode() & 0o077 != 0 {
        return Err("password file must not be group or world readable");
    }
    let password = std::fs::read_to_string(path).map_err(|_| "password file is not readable")?;
    let password = password.trim_end_matches(['\n', '\r']).to_owned();
    if password.is_empty() {
        return Err("password file is empty");
    }
    Ok(password)
}

fn write_secret(dir: &str, name: &str, contents: &str) -> std::io::Result<()> {
    let path = Path::new(dir).join(name);
    let tmp = path.with_extension("tmp");
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)?;
    file.write_all(contents.as_bytes())?;
    if !contents.ends_with('\n') {
        file.write_all(b"\n")?;
    }
    file.sync_all()?;
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
    std::fs::rename(&tmp, &path)?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    Ok(())
}
