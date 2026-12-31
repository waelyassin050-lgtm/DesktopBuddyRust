# Desktop Buddy — GitHub Releases Auto-Update Setup Guide

Desktop Buddy uses **public GitHub Releases** for automatic updates — **no Cloudflare, no R2, no paid hosting, and no bank card required**. Friends do not need a GitHub account or token.

## 1. Create a Public GitHub Repository & Push `DesktopBuddyRust/`
1. Create a **public** repository on GitHub (e.g., `your-name/DesktopBuddy`).
2. Push your code (never commit any API keys or private signing keys).

## 2. Generate Your Ed25519 Release Signing Keypair (Locally)
Run once on your machine (keep the private key secret!):
```powershell
node -e "const c=require('crypto');const k=c.generateKeyPairSync('ed25519');const seed=k.privateKey.export({format:'der',type:'pkcs8'}).subarray(16).toString('hex');const pub=k.publicKey.export({format:'der',type:'spki'}).subarray(12).toString('hex');console.log('PUBLIC_KEY_HEX='+pub);console.log('PRIVATE_SEED_HEX (SAVE IN GITHUB SECRET ONLY!)='+seed);"
```

## 3. Configure GitHub Actions Secret (Only 1 Secret!)
Go to **GitHub Repo → Settings → Secrets and variables → Actions → New repository secret**:
- Name: `ED25519_PRIVATE_KEY_HEX`
- Value: the 64-char `PRIVATE_SEED_HEX` printed above.

*(No Cloudflare tokens or API keys needed — `GITHUB_TOKEN` is built in with least-privilege `contents: write`.)*

## 4. Embed Your Public Key & Repo in `src/updater.rs`
Set these 3 constants in `src/updater.rs`:
```rust
pub const GITHUB_REPO_OWNER: &str = "your-name";
pub const GITHUB_REPO_NAME: &str = "DesktopBuddy";
pub const RELEASE_ED25519_PUBLIC_KEY_HEX: &str = "<your 64-char PUBLIC_KEY_HEX>";
```
Then build your initial standalone release:
```powershell
cargo build --release
```

## 5. Publish Future Updates (Stable or Beta)
Go to **GitHub Repo → Actions → Desktop Buddy Release (GitHub Releases) → Run workflow**:
- Choose `channel`: `beta` (creates a GitHub Pre-release `vX.Y.Z-beta`) or `stable` (creates a normal release `vX.Y.Z`).
- Enter `version` (e.g., `0.5.0`) and `release_notes`.
- GitHub Actions builds, tests, computes SHA-256, signs `manifest-{channel}.json` with Ed25519, self-verifies the signature, and publishes both assets.

## 6. How Friends Receive Updates
Share the single file `dist/desktop_buddy.exe`. Friends need nothing else (no Rust, no Python, no `assets/` folder, no GitHub login). Desktop Buddy automatically checks GitHub Releases 15 seconds after launch and every 6 hours, verifies both **Ed25519 signature** and **SHA-256**, creates a `.exe.bak` backup, and swaps safely with automatic rollback.
