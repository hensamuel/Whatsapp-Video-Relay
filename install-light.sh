#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")"
# Dependências isoladas: não altera a instalação estável do Chromium.
npm --prefix light install --no-audit --no-fund
node --input-type=module -e 'import {makeWASocket,useSqliteAuthState,pino} from "./light/dependencies.js"; if (![makeWASocket,useSqliteAuthState,pino].every(f=>typeof f==="function")) throw Error("API Baileys incompatível"); const a=await useSqliteAuthState({dbPath:":memory:"}); await a.saveCreds(); a.close(); console.log("Dependências do modo leve verificadas")'
