# Help make PC Tune-Up

You don't need to be invited. You make changes in your own copy, then ask for them to be added.

## With Claude

1. Sign in to GitHub and press **Fork** at the top of this repo. That makes your own copy.
2. Connect your GitHub to your own Claude account.
3. Ask Claude to work on your copy. For example: "In my fork of pc-tune-up, add a dark blue theme. Put it on a new branch and open a pull request to xxgamerbubbaxx/pc-tune-up."

## By hand

1. Fork the repo and make a branch.
2. Change the code and push it to your fork.
3. Open a pull request here and say what you changed and why.

## What happens next

GitHub builds your change and tests it on real Windows. If there's a red X, open it to see what broke.

When it's green, you can try your version: open the check, go to **Summary**, and download **PC-Tune-Up** at the bottom.

Bubba looks at it and decides whether to add it.

## Rules

- One change per pull request.
- Every setting must be possible to undo.
- Mark a setting `safe` only if it has no downside.
- Don't touch Windows Update, Defender, Secure Boot or TPM.
- Don't add tracking, ads, or downloads from anywhere except this repo and the news sites.
- Don't change `version` in `Cargo.toml`. Bubba does that when it's time to send an update.
- Don't run `cargo test` on your own PC. The tests change real Windows settings.
