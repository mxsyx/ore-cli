mod args;
mod balance;
mod benchmark;
mod busses;
mod claim;
mod close;
mod config;
mod cu_limits;
mod daemon;
#[cfg(feature = "admin")]
mod initialize;
mod mine;
mod open;
mod pool;
mod priority_fee;
mod records;
mod rewards;
mod send_and_confirm;
mod stake;
mod test;
mod upgrade;
mod utils;

use std::sync::Arc;

use args::*;
use clap::{command, Parser, Subcommand};
use daemon::run_daemon;
use priority_fee::{PriorityFee, PriorityFeeLevel};
use records::Records;
use solana_client::nonblocking::rpc_client::RpcClient;
use solana_sdk::{
    commitment_config::CommitmentConfig,
    signature::{read_keypair_file, Keypair},
};

struct Miner {
    pub keypair_filepath: Option<String>,
    pub priority_fee: PriorityFee,
    pub rpc_client: Arc<RpcClient>,
    pub records: Records,
    pub rt: tokio::runtime::Runtime,
}

#[derive(Subcommand, Debug)]
enum Commands {
    #[command(about = "Fetch an account balance")]
    Balance(BalanceArgs),

    #[command(about = "Benchmark your hashpower")]
    Benchmark(BenchmarkArgs),

    #[command(about = "Fetch the bus account balances")]
    Busses(BussesArgs),

    #[command(about = "Claim your mining rewards")]
    Claim(ClaimArgs),

    #[command(about = "Close your account to recover rent")]
    Close(CloseArgs),

    #[command(about = "Fetch the program config")]
    Config(ConfigArgs),

    #[command(about = "Start mining")]
    Mine(MineArgs),

    #[command(about = "Fetch the current reward rate for each difficulty level")]
    Rewards(RewardsArgs),

    #[command(about = "Stake to earn a rewards multiplier")]
    Stake(StakeArgs),

    #[command(about = "Upgrade your ORE tokens from v1 to v2")]
    Upgrade(UpgradeArgs),

    #[cfg(feature = "admin")]
    #[command(about = "Initialize the program")]
    Initialize(InitializeArgs),

    #[command(about = "Run program in daemon mode")]
    Daemon(DaemonArgs),
}

#[derive(Parser, Debug)]
#[command(about, version)]
struct Args {
    #[arg(
        long,
        value_name = "NETWORK_URL",
        help = "Network address of your RPC provider",
        global = true
    )]
    rpc: Option<String>,

    #[clap(
        global = true,
        short = 'C',
        long = "config",
        id = "PATH",
        help = "Filepath to config file."
    )]
    config_file: Option<String>,

    #[arg(
        long,
        value_name = "KEYPAIR_FILEPATH",
        help = "Filepath to keypair to use",
        global = true
    )]
    keypair: Option<String>,

    #[arg(
        long,
        value_name = "MICROLAMPORTS",
        help = "Number of max microlamports to pay as priority fee per transaction, defaults to 1000000",
        default_value = "1000000",
        global = true
    )]
    max_priority_fee: u64,

    #[arg(
        long,
        value_name = "RATIO",
        help = "Number of priority fee rate to use",
        default_value = "1",
        global = true
    )]
    priority_fee_ratio: f64,

    #[arg(
        long,
        value_name = "LEVEL",
        help = "Number of priority fee rate to use, [low, medium, high]",
        default_value = "high",
        global = true
    )]
    priority_fee_level: PriorityFeeLevel,

    #[arg(
        long,
        value_name = "DAEMON_URL",
        help = "URL of the daemon to connect to",
        global = true
    )]
    daemon_url: Option<String>,

    #[command(subcommand)]
    command: Commands,
}

fn main() {
    tracing_subscriber::fmt::init();

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();

    let rt_mine = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();

    let args = Args::parse();

    // Load the config file from custom path, the default path, or use default config values
    let cli_config = if let Some(config_file) = &args.config_file {
        solana_cli_config::Config::load(config_file).unwrap_or_else(|_| {
            eprintln!("error: Could not find config file `{}`", config_file);
            std::process::exit(1);
        })
    } else if let Some(config_file) = &*solana_cli_config::CONFIG_FILE {
        solana_cli_config::Config::load(config_file).unwrap_or_default()
    } else {
        solana_cli_config::Config::default()
    };

    // Initialize miner.
    let cluster = args.rpc.unwrap_or(cli_config.json_rpc_url);
    let default_keypair = args.keypair.unwrap_or(cli_config.keypair_path);
    let rpc_client = RpcClient::new_with_commitment(cluster, CommitmentConfig::confirmed());

    let miner = Arc::new(Miner::new(
        Arc::new(rpc_client),
        PriorityFee {
            max: args.max_priority_fee,
            ratio: args.priority_fee_ratio,
            level: args.priority_fee_level,
        },
        Some(default_keypair),
        rt_mine,
    ));

    // Fix tokio drop runtime panic
    let miner = Arc::clone(&miner);

    rt.block_on(async {
        // Execute user command.
        match args.command {
            Commands::Balance(args) => {
                miner.balance(args).await;
            }
            Commands::Benchmark(args) => {
                miner.benchmark(args, None).await;
            }
            Commands::Busses(_) => {
                miner.busses().await;
            }
            Commands::Claim(args) => {
                miner.claim(args).await;
            }
            Commands::Close(_) => {
                miner.close().await;
            }
            Commands::Config(_) => {
                miner.config().await;
            }
            Commands::Mine(args) => {
                miner.mine(args, None).await;
            }
            Commands::Rewards(_) => {
                miner.rewards().await;
            }
            Commands::Stake(args) => {
                miner.stake(args).await;
            }
            Commands::Upgrade(args) => {
                miner.upgrade(args).await;
            }
            #[cfg(feature = "admin")]
            Commands::Initialize(_) => {
                miner.initialize().await;
            }
            Commands::Daemon(args) => {
                run_daemon(args, miner).await;
            }
        }
    });
}

impl Miner {
    pub fn new(
        rpc_client: Arc<RpcClient>,
        priority_fee: PriorityFee,
        keypair_filepath: Option<String>,
        rt: tokio::runtime::Runtime,
    ) -> Self {
        Self {
            rpc_client,
            keypair_filepath,
            priority_fee,
            records: Records::new(),
            rt,
        }
    }

    pub fn signer(&self) -> Keypair {
        match self.keypair_filepath.clone() {
            Some(filepath) => read_keypair_file(filepath.clone())
                .expect(format!("No keypair found at {}", filepath).as_str()),
            None => panic!("No keypair provided"),
        }
    }
}
