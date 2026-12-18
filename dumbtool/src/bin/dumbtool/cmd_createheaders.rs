use anyhow::{Context, Result, bail};
use dumbtool::dumb;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;

fn write_header(path: &Path, contents: &str, mode: u32) -> Result<()> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(path)
        .with_context(|| format!("creating {}", path.display()))?;
    file.set_permissions(fs::Permissions::from_mode(mode))?;
    file.write_all(contents.as_bytes())
        .with_context(|| format!("writing {}", path.display()))?;
    file.sync_all()
        .with_context(|| format!("syncing {}", path.display()))?;
    Ok(())
}

pub fn main(directory: &Path) -> Result<()> {
    fs::create_dir_all(directory)
        .with_context(|| format!("creating output directory {}", directory.display()))?;

    let private_path = directory.join("key_private.h");
    let public_path = directory.join("key_public.h");

    // Refuse to overwrite files: generate in a clean directory, then copy both
    // complete headers over the repository's placeholder files.
    for path in [&private_path, &public_path] {
        match fs::symlink_metadata(path) {
            Ok(_) => bail!(
                "refusing to overwrite existing key header {}; choose another output directory",
                path.display()
            ),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(error).with_context(|| format!("inspecting {}", path.display()));
            }
        }
    }

    let (public_key, private_key) = dumb::ed25519_generate_keys()?;
    let private_header = format!(
        "#ifndef _PRIVKEY_HEADER_H\n#define _PRIVKEY_HEADER_H\nstatic const char _ed25519_private_key_hex[] = \"{private_key}\";\n#endif\n"
    );
    let public_header = format!(
        "#ifndef _PUBKEY_HEADER_H\n#define _PUBKEY_HEADER_H\nstatic const char _ed25519_public_key_hex[] = \"{public_key}\";\n#endif\n"
    );

    write_header(&private_path, &private_header, 0o600)?;
    if let Err(error) = write_header(&public_path, &public_header, 0o644) {
        let _ = fs::remove_file(&private_path);
        return Err(error);
    }

    println!("Generated a matching Ed25519 keypair:");
    println!("  {} (private key; mode 0600)", private_path.display());
    println!("  {} (public key; mode 0644)", public_path.display());
    println!();
    println!("Replace the placeholder files in the repository's top-level keys/ directory:");
    println!("  cp key_private.h <repo>/keys/key_private.h");
    println!("  cp key_public.h  <repo>/keys/key_public.h");
    println!("The server compiles key_private.h into its C payload signer.");
    println!("The phone daemon compiles key_public.h into its C payload verifier.");
    println!("Rebuild and deploy both sides so every device trusts this public key.");
    println!("KEEP key_private.h SECRET. Never commit it, publish it, or regenerate");
    println!("a deployed keypair unless you also update every device's public key.");
    Ok(())
}
