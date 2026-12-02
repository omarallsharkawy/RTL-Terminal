use std::path::Path;
use twitty_ai::engine::policy::{command_with_options, Approval, PolicyOptions};
use twitty_ai::engine::{CommandApprovalMode, SudoPolicy};

#[test]
fn sudo_policy_deny_ask_and_allow() {
    let root = Path::new("/tmp");
    let cwd = Path::new("/tmp");

    // Default: hard-deny sudo.
    assert!(matches!(
        command_with_options(
            root,
            cwd,
            "sudo systemctl restart nginx",
            &[],
            false,
            PolicyOptions::default(),
        ),
        Approval::Deny(_)
    ));

    // SudoPolicy::Ask prompts even under AlwaysAllow.
    assert_eq!(
        command_with_options(
            root,
            cwd,
            "sudo systemctl restart nginx",
            &[],
            false,
            PolicyOptions {
                command_approval: CommandApprovalMode::AlwaysAllow,
                sudo_policy: SudoPolicy::Ask,
                is_remote: true,
            },
        ),
        Approval::Prompt
    );

    // SudoPolicy::Allow + AlwaysAllow auto-runs non-catastrophic sudo commands.
    assert_eq!(
        command_with_options(
            root,
            cwd,
            "sudo systemctl restart nginx",
            &[],
            false,
            PolicyOptions {
                command_approval: CommandApprovalMode::AlwaysAllow,
                sudo_policy: SudoPolicy::Allow,
                is_remote: true,
            },
        ),
        Approval::Allow
    );

    // Catastrophic hard-denies remain blocked even with SudoPolicy::Allow + AlwaysAllow.
    assert!(matches!(
        command_with_options(
            root,
            cwd,
            "sudo dd of=/dev/sda if=/dev/zero",
            &[],
            false,
            PolicyOptions {
                command_approval: CommandApprovalMode::AlwaysAllow,
                sudo_policy: SudoPolicy::Allow,
                is_remote: true,
            },
        ),
        Approval::Deny(_)
    ));

    // Remote SSH package manager is permitted when sudo_policy is enabled.
    assert_eq!(
        command_with_options(
            root,
            cwd,
            "sudo apt-get update",
            &[],
            false,
            PolicyOptions {
                command_approval: CommandApprovalMode::AlwaysAllow,
                sudo_policy: SudoPolicy::Allow,
                is_remote: true,
            },
        ),
        Approval::Allow
    );
}

#[test]
fn readonly_auto_permits_safe_inspection_and_prompts_mutations() {
    let root = Path::new("/tmp");
    let cwd = Path::new("/tmp");
    let opts = PolicyOptions {
        command_approval: CommandApprovalMode::ReadOnlyAuto,
        sudo_policy: SudoPolicy::Ask,
        is_remote: true,
    };

    assert_eq!(
        command_with_options(root, cwd, "df -h", &[], true, opts),
        Approval::Allow
    );
    assert_eq!(
        command_with_options(root, cwd, "systemctl status nginx", &[], true, opts),
        Approval::Allow
    );
    assert_eq!(
        command_with_options(root, cwd, "docker ps -a", &[], true, opts),
        Approval::Allow
    );
    // Mutations still prompt.
    assert_eq!(
        command_with_options(root, cwd, "systemctl restart nginx", &[], true, opts),
        Approval::Prompt
    );
    assert_eq!(
        command_with_options(root, cwd, "rm foo.txt", &[], true, opts),
        Approval::Prompt
    );
}
