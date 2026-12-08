use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use phoehnlix::app::AppState;
use phoehnlix::auth::{Auth, create_invite};
use phoehnlix::config::Config;
use phoehnlix::db::Db;
use phoehnlix::push::Push;
use sqlx::Row;
use tracing_subscriber::EnvFilter;

const USAGE: &str = "\
usage: phoehnlix --config <file.toml> [command]

commands:
  serve               run the bridge endpoint and the web app (default)
  users               list users and their passkeys
  invite <user-id>    print a link for registering a passkey for an existing user
  invite --new        create a new user and print their invite link";

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let args: Vec<String> = std::env::args().skip(1).collect();
    let (config_path, command) = match args.as_slice() {
        [flag, path, command @ ..] if flag == "--config" => (PathBuf::from(path), command),
        _ => bail!("{USAGE}"),
    };
    let config = Config::load(&config_path)?;
    let db = Db::connect(&config.database, config.zone()?).await?;

    let command: Vec<&str> = command.iter().map(String::as_str).collect();
    match command.as_slice() {
        [] | ["serve"] => serve(config, db).await,
        ["users"] => users(&db).await,
        ["invite", "--new"] => {
            let user_id: i64 = sqlx::query_scalar("INSERT INTO Users DEFAULT VALUES RETURNING id")
                .fetch_one(db.pool())
                .await?;
            println!("created user {user_id}");
            invite(&config, &db, user_id).await
        }
        ["invite", user_id] => {
            let user_id = user_id.parse().context("user id must be a number")?;
            invite(&config, &db, user_id).await
        }
        _ => bail!("{USAGE}"),
    }
}

async fn serve(config: Config, db: Db) -> Result<()> {
    let push = Push::new(db.clone(), &config.public_url).await?;
    let state = AppState {
        db: db.clone(),
        auth: Arc::new(Auth::new(&config.public_url()?)?),
        push: push.clone(),
    };
    let bridge = tokio::net::TcpListener::bind(config.bridge_listen)
        .await
        .with_context(|| format!("cannot listen on {}", config.bridge_listen))?;
    let app = tokio::net::TcpListener::bind(config.app_listen)
        .await
        .with_context(|| format!("cannot listen on {}", config.app_listen))?;
    tracing::info!("bridge endpoint listening on {}", config.bridge_listen);
    tracing::info!(
        "web app listening on {} for {}",
        config.app_listen,
        config.public_url
    );

    // SIGTERM matters in a container: as PID 1 without a handler the process would ignore it.
    let shutdown = || async {
        let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("cannot install the SIGTERM handler");
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = term.recv() => {}
        }
    };
    tokio::try_join!(
        axum::serve(bridge, phoehnlix::bridge::router(db, Some(push)))
            .with_graceful_shutdown(shutdown()),
        axum::serve(app, phoehnlix::app::router(state)).with_graceful_shutdown(shutdown()),
    )?;
    Ok(())
}

async fn users(db: &Db) -> Result<()> {
    let rows = sqlx::query(
        "SELECT u.id, p.name, (SELECT count(*) FROM Passkeys k WHERE k.user_id = u.id) AS keys \
         FROM Users u LEFT JOIN Profiles p ON p.user_id = u.id ORDER BY u.id",
    )
    .fetch_all(db.pool())
    .await?;
    println!("{:>4}  {:<20}  passkeys", "id", "profile");
    for row in rows {
        let name: Option<String> = row.try_get("name")?;
        let id: i64 = row.try_get("id")?;
        let keys: i64 = row.try_get("keys")?;
        println!("{id:>4}  {:<20}  {keys}", name.as_deref().unwrap_or("-"));
    }
    Ok(())
}

async fn invite(config: &Config, db: &Db, user_id: i64) -> Result<()> {
    let exists: Option<i64> = sqlx::query_scalar("SELECT id FROM Users WHERE id = ?")
        .bind(user_id)
        .fetch_optional(db.pool())
        .await?;
    if exists.is_none() {
        bail!("there is no user {user_id}; see `phoehnlix users`");
    }
    let token = create_invite(db.pool(), user_id).await?;
    let mut url = config.public_url()?;
    url.set_path("/register");
    // In the fragment, so the token does not end up in server or proxy logs.
    url.set_fragment(Some(&token));
    println!("invite link for user {user_id}, valid for 7 days:\n{url}");
    Ok(())
}
