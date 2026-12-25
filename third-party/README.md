# third-party

Per-clone fetched SDKs, gitignored - never committed. Run `just dlss-sdk`
to fetch the pinned NVIDIA DLSS SDK sparse (headers, link stubs,
redistributable DLLs, programming guides). Cloning it means accepting
NVIDIA's SDK license.

`bevy_oxr/` is the exception: vendored source, committed, with its own licenses
(see its README).
