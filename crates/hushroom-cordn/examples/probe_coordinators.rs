//! Times a round trip to each coordinator given on the command line, with a
//! throwaway key: no account is involved. Each argument is
//! `label=pubkey_hex=relay,relay,...`.
//!
//! First prints the relay list the coordinator publishes for itself, then
//! times its key-package list for the throwaway key, which is empty: what
//! matters is how long the answer takes.

use std::{sync::Arc, time::Instant};

use hushroom_cordn::contextvm::client::{
    ContextVmClient, ContextVmConfig, ContextVmTransport, RelayTransport,
};
use hushroom_cordn::contextvm::coordinator::CordnCoordinatorApi;
use hushroom_cordn::instance;
use hushroom_cordn::nostr::{NostrKeys, profiles, relay::RelayPool};

#[tokio::main]
async fn main() {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    for argument in std::env::args().skip(1) {
        let mut parts = argument.splitn(3, '=');
        let (Some(label), Some(pubkey), Some(relays)) = (parts.next(), parts.next(), parts.next())
        else {
            eprintln!("expected label=pubkey=relay,relay: {argument}");
            continue;
        };
        let relays: Vec<String> = relays.split(',').map(str::to_owned).collect();
        let keys = Arc::new(NostrKeys::generate());
        let pool = RelayPool::new(Some(keys.clone()));
        // What the coordinator itself says its relays are (its NIP-65 list).
        let discovery: Vec<String> = instance::active()
            .profile_relays
            .iter()
            .map(|relay| (*relay).to_owned())
            .collect();
        match profiles::fetch_coordinator_relays(&pool, pubkey, &discovery).await {
            Some(row) => println!(
                "{label:<26} publishes: {}",
                profiles::merged_coordinator_relays(&row).join(", ")
            ),
            None => println!("{label:<26} publishes no relay list on the discovery relays"),
        }
        let transport: Arc<dyn ContextVmTransport> =
            Arc::new(RelayTransport::new(pool, relays.clone()));
        let config = ContextVmConfig::default();
        let stable = ContextVmClient::new(pubkey, keys.clone(), transport.clone(), config.clone());
        let ephemeral = ContextVmClient::new(pubkey, keys, transport, config);
        let api = CordnCoordinatorApi::new(stable, ephemeral);
        for round in 1..=2 {
            let started = Instant::now();
            let answer = match api.kp_list().await {
                Ok(_) => "answered".to_owned(),
                Err(error) => format!("no answer: {error}"),
            };
            println!(
                "{label:<26} {} relay(s)  try {round}: {:>6} ms  {answer}",
                relays.len(),
                started.elapsed().as_millis()
            );
        }
    }
}
