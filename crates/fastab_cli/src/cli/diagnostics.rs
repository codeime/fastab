use std::io::{IsTerminal, stdout};
use std::process::ExitCode;

use anstream::println;
use clap::Args;
use crossterm::terminal::{Clear, ClearType};
use crossterm::{cursor, execute};
use eyre::{ContextCompat, Result};
use fastab_diagnostic::Diagnostics;
use fastab_ipc::local::send_recv_command_to_socket;
use fastab_proto::local::command::Command;
use fastab_proto::local::command_response::Response;
use fastab_proto::local::{DiagnosticsCommand, DiagnosticsResponse, IntegrationAction, TerminalIntegrationCommand};

use super::OutputFormat;
use crate::util::spinner::Spinner;

#[derive(Debug, Args, PartialEq, Eq)]
pub struct DiagnosticArgs {
    /// The format of the output
    #[arg(long, short, value_enum, default_value_t)]
    format: OutputFormat,
    /// Force limited diagnostic output
    #[arg(long)]
    force: bool,
}

impl DiagnosticArgs {
    pub async fn execute(&self) -> Result<ExitCode> {
        #[cfg(target_os = "macos")]
        if !self.force && !crate::util::desktop::desktop_app_running() {
            use fastab_util::{CLI_BINARY_NAME, PRODUCT_NAME};
            use owo_colors::OwoColorize;

            println!(
                "\n→ {PRODUCT_NAME} app is not running.\n  Please launch {PRODUCT_NAME} app with {} or run {} to get limited diagnostics.",
                format!("{CLI_BINARY_NAME} launch").magenta(),
                format!("{CLI_BINARY_NAME} diagnostic --force").magenta()
            );
            return Ok(ExitCode::FAILURE);
        }

        let spinner = if stdout().is_terminal() {
            Some(Spinner::new("Generating..."))
        } else {
            None
        };

        if spinner.is_some() {
            execute!(std::io::stdout(), cursor::Hide)?;

            ctrlc::set_handler(move || {
                execute!(std::io::stdout(), cursor::Show).ok();
                std::process::exit(1);
            })?;
        }

        let diagnostics = Diagnostics::new().await;

        if let Some(spinner) = spinner {
            drop(spinner);
            execute!(std::io::stdout(), Clear(ClearType::CurrentLine), cursor::Show)?;
            println!();
        }

        self.format.print(
            || diagnostics.user_readable().expect("Failed to run user_readable()"),
            || &diagnostics,
        );

        Ok(ExitCode::SUCCESS)
    }
}

pub async fn get_diagnostics() -> Result<DiagnosticsResponse> {
    let response = send_recv_command_to_socket(Command::Diagnostics(DiagnosticsCommand {}))
        .await?
        .context("Received EOF while reading diagnostics")?;

    match response.response {
        Some(Response::Diagnostics(diagnostics)) => Ok(diagnostics),
        _ => eyre::bail!("Invalid response"),
    }
}

pub async fn verify_integration(integration: impl Into<String>) -> Result<String> {
    let response = send_recv_command_to_socket(Command::TerminalIntegration(TerminalIntegrationCommand {
        identifier: integration.into(),
        action: IntegrationAction::VerifyInstall as i32,
    }))
    .await?
    .context("Received EOF while getting terminal integration")?;

    let message = match response.response {
        Some(Response::Success(success)) => success.message,
        Some(Response::Error(error)) => error.message,
        _ => eyre::bail!("Invalid response"),
    };

    message.context("No message found")
}
