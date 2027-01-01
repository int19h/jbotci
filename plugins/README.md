# Plugin packages

Run `cargo xtask plugins check` to build and validate the packages, then run
`cargo xtask plugins build --out DIR` with an empty output directory to create
the distribution tree and archives. Review the output against the source commit.

Change the bundle version in `plugins/release.toml`: use a patch version for a
spelling correction, a minor version for a new workflow, and a major version for
an incompatible change. The bundle has its own version, separate from the server.

Do not publish any package before the privacy, terms, and support pages in step 4
have been approved and published.

Regenerate the Antigravity logo with Pillow:

```sh
python3 -c 'from PIL import Image; im=Image.open("crates/jbotci-ui/assets/icons/jbotci-icon-512.png").convert("RGBA").resize((410,410),Image.Resampling.LANCZOS); out=Image.new("RGBA",(512,512)); out.alpha_composite(im,(51,51)); out.save("plugins/assets/logo-margin.png")'
```
