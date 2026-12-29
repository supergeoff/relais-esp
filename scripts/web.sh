#!/usr/bin/env bash
# Lance la page du simulateur, servie sur http://127.0.0.1:8765/ (la seule adresse que le relais
# accepte, et les navigateurs exigent localhost pour le micro).
#
# Usage : scripts/web.sh           compile puis sert la page
#         scripts/web.sh --build   compile seulement
cd "$(dirname "$0")/.." && exec blood run sim.main -- "$@"
