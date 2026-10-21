> **Notice (2026-10-20):** The ARXSHIP master blueprint is not in this repository. The lines below were already in this file. They are `.gitignore` rules and a folder sketch, not a product blueprint, and are kept unchanged. Do not treat them as product requirements.

node_modules/
dist/
target/

.env
.env.*
!.env.example

.DS_Store
*.log

.vscode/
.idea/

arxship/
├── docs/
│   └── ARXSHIP_MASTER_BLUEPRINT.md
├── src/
├── src-tauri/
├── backend/
├── app/
├── package.json
├── package-lock.json
├── docker-compose.yml
├── vite.config.ts
├── tsconfig.json
└── README.md