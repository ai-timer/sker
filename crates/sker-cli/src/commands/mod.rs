mod agent;
mod baseline;
mod capture;
mod check;
mod compile;
mod doctor;
mod governance;
mod hook;
mod init;
mod interaction;
mod mcp;
mod model;
mod preset;
mod support;
mod sync;
pub mod telemetry;
mod verify_credential;

use crate::Command;
use anyhow::Result;

pub async fn run(command: Command) -> Result<()> {
    match command {
        Command::Sync { repo } => sync::sync(&repo),
        Command::Cache { operation, repo } => match operation {
            crate::CacheCommand::Prune => sync::prune_cache(&repo),
        },
        Command::Compile {
            repo,
            playbook,
            out,
            update_lock,
            check,
        } => compile::run(
            Some(&repo),
            playbook.as_deref(),
            out.as_deref(),
            update_lock,
            check,
        ),
        Command::Capture {
            repo,
            source,
            before,
            after,
            intent,
            language,
            expected,
            domain,
            title,
            synonyms,
            dry_run,
        } => capture::run(
            &repo,
            capture::CaptureOptions {
                source: source.as_deref(),
                before: before.as_deref(),
                after: after.as_deref(),
                intent: intent.as_deref(),
                language: language.as_deref(),
                expected: &expected,
                domain: domain.as_deref(),
                title: title.as_deref(),
                synonyms: &synonyms,
                dry_run,
            },
        ),
        Command::Check {
            bundle,
            repo,
            ci,
            sarif,
            json,
            base,
            credential,
            no_auto_compile,
        } => check::run(check::CheckOptions {
            path: Some(&repo),
            bundle_override: bundle.as_deref(),
            ci,
            sarif: sarif.as_deref(),
            json_path: json.as_deref(),
            base: base.as_deref(),
            credential: credential.as_deref(),
            no_auto_compile,
        }),
        Command::Consult {
            bundle,
            intent,
            named_paths,
            pos_intent,
            pos_paths,
            repo,
            no_auto_compile,
        } => {
            let actual_intent = intent.or(pos_intent).unwrap_or_default();
            let actual_paths = if !named_paths.is_empty() {
                named_paths
            } else {
                pos_paths
            };
            interaction::consult(
                Some(&repo),
                bundle.as_deref(),
                &actual_intent,
                &actual_paths,
                no_auto_compile,
            )
        }
        Command::Search {
            bundle,
            query,
            pos_query,
            repo,
            no_auto_compile,
        } => {
            let actual_query = query.or(pos_query).unwrap_or_default();
            interaction::search(
                Some(&repo),
                bundle.as_deref(),
                &actual_query,
                no_auto_compile,
            )
        }
        Command::Attest {
            repo,
            semantic,
            output,
        } => interaction::attest(Some(&repo), &semantic, output.as_deref()),
        Command::VerifyCredential {
            credential,
            report,
            adjudications,
            pr_context,
        } => verify_credential::run(
            &credential,
            &report,
            adjudications.as_deref(),
            pr_context.as_deref(),
        ),
        Command::Propose {
            entry,
            rationale,
            repo,
        } => interaction::propose(Some(&repo), &entry, &rationale),
        Command::Replay { from, to, repo } => interaction::replay(Some(&repo), &from, &to),
        Command::Rule { operation, repo } => match operation {
            crate::RuleCommand::Template { operation } => run_template(&repo, operation),
        },
        Command::Preset { operation, repo } => run_template(&repo, operation),
        Command::Model { operation } => match operation {
            crate::ModelCommand::Download { model, url } => model::download(&model, url.as_deref()),
            crate::ModelCommand::Status => model::status(),
        },
        Command::Init {
            repo,
            agents,
            git_hooks,
            with_presets,
            wrapper,
        } => init::run(&repo, &agents, git_hooks, with_presets, wrapper),
        Command::Agent { operation, repo } => match operation {
            crate::AgentCommand::List => agent::list(&repo),
            crate::AgentCommand::Add {
                name,
                custom_name,
                rules_file,
                mcp_file,
            } => agent::add(
                &repo,
                &name,
                custom_name.as_deref(),
                rules_file.as_deref(),
                mcp_file.as_deref(),
            ),
            crate::AgentCommand::Remove { name } => agent::remove(&repo, &name),
            crate::AgentCommand::McpConfig => {
                agent::mcp_config();
                Ok(())
            }
        },
        Command::Doctor { repo } => doctor::run(&repo),
        Command::Governance { operation } => match operation {
            crate::GovernanceCommand::Sync {
                repo,
                ledger_url,
                playbook_repo,
                dry_run,
            } => {
                let report = governance::sync(
                    &repo,
                    ledger_url.as_deref(),
                    playbook_repo.as_deref(),
                    dry_run,
                )?;
                println!("{}", serde_json::to_string_pretty(&report)?);
                if !report.ledger_reachable {
                    anyhow::bail!("Ledger health endpoint is unreachable");
                }
                Ok(())
            }
        },
        Command::Baseline { operation, repo } => baseline::run(&repo, operation),
        Command::Mcp {
            repo,
            http,
            token,
            allowed_hosts,
            no_auto_compile,
        } => {
            mcp::run(
                Some(&repo),
                http.as_deref(),
                token.as_deref(),
                &allowed_hosts,
                no_auto_compile,
            )
            .await
        }
        Command::Hook {
            repo,
            event,
            pos_event,
            hard_block,
            budget_ms,
            no_auto_compile,
        } => hook::run(
            Some(&repo),
            event.as_deref(),
            pos_event.as_deref(),
            hard_block,
            budget_ms,
            no_auto_compile,
        ),
    }
}

pub use support::{atomic_json, bundle, find_repo, load_baseline};

fn run_template(repo: &std::path::Path, operation: crate::TemplateCommand) -> Result<()> {
    match operation {
        crate::TemplateCommand::List => preset::list(),
        crate::TemplateCommand::Show {
            pack,
            rule_id,
            yaml,
            fixtures,
        } => preset::show(&pack, rule_id.as_deref(), yaml, fixtures),
        crate::TemplateCommand::Import {
            pack,
            conflict,
            only,
            dry_run,
            from,
        } => preset::import(
            repo,
            &pack,
            &conflict,
            only.as_deref(),
            dry_run,
            from.as_deref(),
        ),
    }
}
