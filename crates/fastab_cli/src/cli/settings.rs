use std::process::ExitCode;

use anstream::println;
use clap::{ArgGroup, Args, Parser, Subcommand};
use eyre::{Result, WrapErr, bail};
use fastab_ipc::local::open_ui_element;
use fastab_os_shim::Os;
use fastab_proto::local::UiElement;
use fastab_settings::JsonStore;
use fastab_util::{CLI_BINARY_NAME, directories, system_info};
use globset::Glob;
use serde_json::json;

use super::OutputFormat;
use crate::cli::Cli;
use crate::util::desktop::{LaunchArgs, launch_fastab_desktop};
use crate::util::{CliContext, app_not_running_message};

#[derive(Debug, Subcommand, PartialEq, Eq)]
pub enum SettingsSubcommands {
    /// Open the settings file
    Open,
    /// List configured settings
    List {
        /// Format of the output
        #[arg(long, short, value_enum, default_value_t)]
        format: OutputFormat,
    },
}

#[derive(Debug, Args, PartialEq, Eq)]
#[command(subcommand_negates_reqs = true)]
#[command(args_conflicts_with_subcommands = true)]
#[command(group(ArgGroup::new("vals").requires("key").args(&["value", "format"])))]
pub struct SettingsArgs {
    #[command(subcommand)]
    cmd: Option<SettingsSubcommands>,
    /// key
    key: Option<String>,
    /// value
    value: Option<String>,
    /// Delete a key (No value needed)
    #[arg(long, short)]
    delete: bool,
    /// Format of the output
    #[arg(long, short, value_enum, default_value_t)]
    format: OutputFormat,
}

impl SettingsArgs {
    pub async fn execute(&self, cli_context: &CliContext) -> Result<ExitCode> {
        macro_rules! print_connection_error {
            () => {
                println!("{}", app_not_running_message());
            };
        }

        match self.cmd {
            Some(SettingsSubcommands::Open) => {
                let file = directories::settings_path().context("Could not get settings path")?;
                if cli_context.context().platform().os() == Os::Mac {
                    tokio::process::Command::new("open").arg(file).output().await?;
                    Ok(ExitCode::SUCCESS)
                } else if let Ok(editor) = cli_context.context().env().get("EDITOR") {
                    tokio::process::Command::new(editor).arg(file).spawn()?.wait().await?;
                    Ok(ExitCode::SUCCESS)
                } else {
                    bail!("The EDITOR environment variable is not set")
                }
            },
            Some(SettingsSubcommands::List { format }) => {
                let settings = fastab_settings::OldSettings::load()?;
                let map = &*settings.map();
                match format {
                    OutputFormat::Plain => {
                        for (key, value) in map {
                            // A string setting prints bare, so the output can be
                            // fed back to `ftab settings <key> <value>` as-is.
                            match value.as_str() {
                                Some(value) => println!("{key} = {value}"),
                                None => println!("{key} = {value}"),
                            }
                        }
                    },
                    OutputFormat::Json => println!("{}", serde_json::to_string(map)?),
                    OutputFormat::JsonPretty => println!("{}", serde_json::to_string_pretty(map)?),
                }
                Ok(ExitCode::SUCCESS)
            },
            None => match &self.key {
                Some(key) => match (&self.value, self.delete) {
                    (Some(_), true) => Err(eyre::eyre!(
                        "the argument '--delete' cannot be used with '[VALUE]'\n Usage: q settings --delete {key}"
                    )),
                    (None, false) => match fastab_settings::settings::get_value(key)? {
                        Some(value) => {
                            match self.format {
                                OutputFormat::Plain => match value.as_str() {
                                    Some(value) => println!("{value}"),
                                    None => println!("{value:#}"),
                                },
                                OutputFormat::Json => println!("{value}"),
                                OutputFormat::JsonPretty => println!("{value:#}"),
                            }
                            Ok(ExitCode::SUCCESS)
                        },
                        None => match self.format {
                            OutputFormat::Plain => Err(eyre::eyre!("No value associated with {key}")),
                            OutputFormat::Json | OutputFormat::JsonPretty => {
                                println!("null");
                                Ok(ExitCode::SUCCESS)
                            },
                        },
                    },
                    (Some(value_str), false) => {
                        let value = serde_json::from_str(value_str).unwrap_or_else(|_| json!(value_str));
                        fastab_settings::settings::set_value(key, value)?;
                        Ok(ExitCode::SUCCESS)
                    },
                    (None, true) => {
                        let glob = Glob::new(key).context("Could not create glob")?.compile_matcher();
                        let settings = fastab_settings::OldSettings::load()?;
                        let map = settings.map();
                        let keys_to_remove = map.keys().filter(|key| glob.is_match(key)).collect::<Vec<_>>();

                        match keys_to_remove.len() {
                            0 => {
                                return Err(eyre::eyre!("No settings found matching {key}"));
                            },
                            1 => {
                                println!("Removing {:?}", keys_to_remove[0]);
                                fastab_settings::settings::remove_value(keys_to_remove[0])?;
                            },
                            _ => {
                                println!("Removing:");
                                for key in &keys_to_remove {
                                    println!("  - {key}");
                                }

                                for key in &keys_to_remove {
                                    fastab_settings::settings::remove_value(key)?;
                                }
                            },
                        }

                        Ok(ExitCode::SUCCESS)
                    },
                },
                None => {
                    if self.delete {
                        return Err(eyre::eyre!(
                            "the argument '--delete' requires a <KEY>\n Usage: q settings --delete <KEY>"
                        ));
                    }

                    if system_info::is_remote() {
                        Cli::parse_from([CLI_BINARY_NAME, "settings", "--help"]);
                        return Ok(ExitCode::SUCCESS);
                    }

                    launch_fastab_desktop(LaunchArgs {
                        wait_for_socket: true,
                        open_dashboard: false,
                        immediate_update: true,
                        verbose: true,
                    })?;

                    match open_ui_element(UiElement::Settings, None).await {
                        Ok(()) => Ok(ExitCode::SUCCESS),
                        Err(err) => {
                            print_connection_error!();
                            Err(err.into())
                        },
                    }
                },
            },
        }
    }
}
