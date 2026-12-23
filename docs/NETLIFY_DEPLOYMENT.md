# Qoin Netlify production deployment

The canonical production web domain is `https://qoin.co.ke` (with `https://qoiny.netlify.app` retained as the Netlify-hosted fallback) and it calls the public Render Qoin backend at `https://qoin-full-repo.onrender.com`.

The repository workflow `.github/workflows/netlify-deploy.yml` deploys from `master` when web/core files or the deployment scripts change. It uses these GitHub repository secrets:

| Secret | Type | Source |
|---|---|---|
| `NETLIFY_AUTH_TOKEN` | Secret string | Create a Netlify personal access token with permission to deploy the Qoin site. Never commit or print it. |
| `NETLIFY_SITE_ID` | UUID string | The site ID for the Qoin production site that serves `qoiny.netlify.app`. |

Both secrets are optional for CI execution: if either is absent, the deployment job reports that it skipped. The independent production smoke check remains strict and fails until the deployed web bundle references the public gateway and Render reports the current master SHA.

The deployment script builds with `VITE_QOIN_API_URL=https://qoin-full-repo.onrender.com`. The smoke test checks the compiled JavaScript, the gateway health response and deployed SHA, protected-route authentication, and CORS. It never submits, cancels, or reconciles a live order.
