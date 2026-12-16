# Security Policy

## Supported Versions

LingSense is pre-1.0 software. Security fixes are applied to the latest commit on the `dev` branch and the latest tagged release.

## Reporting a Vulnerability

Please **do not** report security vulnerabilities through public GitHub issues, discussions, or pull requests.

Instead, report them privately to the maintainers through GitHub's vulnerability reporting (Security → Report a vulnerability on the repository page). Include:

- a description of the issue and its impact;
- steps to reproduce or a proof of concept;
- affected version or commit;
- any suggested mitigation.

You can expect an acknowledgement and a first assessment, and we will coordinate disclosure with you after a fix is available. Please give us a reasonable window to address the issue before publishing details.

## Scope

Reports are most valuable when they affect:

- authentication, sessions, permission checks, or data-scope enforcement;
- the SM2/SM4/SM3 transport encryption path or request/response handling;
- file upload, download, or object-storage authorization;
- script execution limits, Host API boundaries, or server-side request handling;
- credential handling or secret leakage in default configuration.

## Hardening Checklist for Deployments

- Never commit `.env` or credentials; credentials are read only from environment variables or `.env`.
- Replace all default credentials in `docker/compose.yaml` and `config/config.toml` before exposing a deployment.
- Set `BOOTSTRAP_ADMIN_PASSWORD` explicitly and change it after the first login.
- Terminate TLS in front of the service and configure `server.trusted_proxies` when behind a reverse proxy.
- Enable SM2/SM4/SM3 transport encryption (`CRYPTO_SM2_PRIVATE_KEY`) when handling sensitive payloads.
