#!/bin/bash
# The certificate Bunni is signed with (updates-v2 spec 9.5, 10.12). Installed copies accept updates signed with
# this exact certificate only, so a new one means everyone reinstalls by hand. Nothing here makes a certificate
# unless the first argument is --new or --backup.
#
#   scripts/fork_certificate.sh                         help, and the SHA-1 of the certificate on this Mac
#   scripts/fork_certificate.sh --environment signing   copy the existing certificate into that GitHub environment
#   scripts/fork_certificate.sh --backup                make a spare (kept on this Mac only, uploaded nowhere)
#   scripts/fork_certificate.sh --use-spare             emergency: the spare becomes the signing certificate
#   scripts/fork_certificate.sh --new [--rotate]        a first certificate, or (with --rotate) a replacement
set -euo pipefail
repo=${FORK_REPO:-ayyneya/recall-bnuy}
kept=${FORK_CERT_FILE:-$HOME/.recalldiscord-certificate.p12}
spare=${FORK_CERT_SPARE:-$HOME/.recalldiscord-certificate-spare.p12}
pinned=26df528b7852fe567b835e08371499b7415d5dd9
item=RecallDiscordCertificate
spare_item=RecallDiscordCertificateSpare
missing="The certificate file is not on this Mac. Put your copy back at $kept first. This script will not make a new one."

stop() { printf '%s\n' "$*" >&2; exit 1; }
password_of() { security find-generic-password -a "$USER" -s "$1" -w 2>/dev/null || true; }
# The leaf SHA-1 of a .p12 (the value installed copies pin). Passwords reach openssl through the environment only.
leaf() {
    local file=$1 secret=$2 pem
    pem=$(PASSWORD=$secret openssl pkcs12 -in "$file" -nokeys -clcerts -passin env:PASSWORD 2>/dev/null) \
        || pem=$(PASSWORD=$secret openssl pkcs12 -legacy -in "$file" -nokeys -clcerts -passin env:PASSWORD 2>/dev/null) \
        || stop "$file could not be read with the password in the keychain."
    printf '%s\n' "$pem" | openssl x509 -outform der | shasum -a 1 | cut -d' ' -f1
}
has_secret() {  # repository level, or in the signing environment
    gh secret list --repo "$repo" --json name --jq '.[].name' 2>/dev/null | grep -qx FORK_CERT_P12 && return 0
    gh secret list --repo "$repo" --env signing --json name --jq '.[].name' 2>/dev/null | grep -qx FORK_CERT_P12
}
upload() {  # file, password, environment
    base64 -i "$1" | gh secret set FORK_CERT_P12 --repo "$repo" --env "$3"
    printf %s "$2" | gh secret set FORK_CERT_PASSWORD --repo "$repo" --env "$3"
}
make() {  # file, password
    local folder
    folder=$(mktemp -d)
    # shellcheck disable=SC2064
    trap "rm -rf '$folder'" EXIT
    cat > "$folder/certificate.cnf" <<CNF
[req]
distinguished_name=name
x509_extensions=use
prompt=no
[name]
CN=RecallDiscord
[use]
basicConstraints=critical,CA:false
keyUsage=critical,digitalSignature
extendedKeyUsage=critical,codeSigning
CNF
    openssl req -x509 -newkey rsa:3072 -nodes -days 7300 -keyout "$folder/key" -out "$folder/certificate" -config "$folder/certificate.cnf" 2>/dev/null
    local legacy=()
    openssl version | grep -q LibreSSL || legacy=(-legacy)
    (umask 077; PASSWORD=$2 openssl pkcs12 -export ${legacy[@]+"${legacy[@]}"} -inkey "$folder/key" -in "$folder/certificate" -out "$1" -passout env:PASSWORD)
    chmod 600 "$1"
}
finish() {  # file, password
    printf 'Leaf SHA-1: %s\nFile: %s\n' "$(leaf "$1" "$2")" "$1"
}

case ${1:-} in
    '')
        sed -n '2,10p' "$0" | sed 's/^# \{0,1\}//'
        if [ -f "$kept" ]; then printf '\nOn this Mac: %s, leaf SHA-1 %s (installed copies pin %s)\n' "$kept" "$(leaf "$kept" "$(password_of $item)")" "$pinned"
        else printf '\nNo certificate file on this Mac at %s.\n' "$kept"; fi
        exit 0;;
    --environment)
        environment=${2:-}
        [ -n "$environment" ] || stop "Name the environment: --environment signing"
        [ -f "$kept" ] || stop "$missing"
        password=$(password_of $item)
        [ -n "$password" ] || stop "The keychain has no $item password."
        found=$(leaf "$kept" "$password")
        [ "$found" = "$pinned" ] || stop "$kept has leaf $found, not the pinned $pinned: it is not the certificate installed copies accept. Nothing was uploaded."
        upload "$kept" "$password" "$environment"
        echo "The certificate is now a secret of the $environment environment."
        finish "$kept" "$password";;
    --backup)
        [ ! -e "$spare" ] || stop "$spare already exists: nothing done."
        password=$(openssl rand -hex 24)
        make "$spare" "$password"
        security add-generic-password -U -a "$USER" -s $spare_item -w "$password"
        echo "Made a spare certificate. It was uploaded nowhere. Its SHA-1 goes into Brand.updateTrust backups in the next client release; keep the file and its password ($spare_item in your keychain) offline, apart from the first."
        finish "$spare" "$password";;
    --use-spare)
        [ -f "$spare" ] || stop "The spare is not on this Mac at $spare."
        password=$(password_of $spare_item)
        [ -n "$password" ] || stop "The keychain has no $spare_item password."
        found=$(leaf "$spare" "$password")
        printf 'This makes the spare (%s) the signing certificate. Copies that do not list it must reinstall by hand.\nType use-spare to go on: ' "$found"
        read -r answer
        [ "$answer" = use-spare ] || stop "Nothing done."
        upload "$spare" "$password" signing
        echo "The spare now signs releases. Change two lines, then release:"
        echo "  .github/workflows/fork-release.yml and scripts/fork_*: the leaf literal $pinned becomes $found"
        echo "  app/Sources/Brand.swift: the signing leaf becomes $found, and backups must not list the old one"
        finish "$spare" "$password";;
    --new)
        if has_secret; then
            [ "${2:-}" = --rotate ] || stop "The fork already has a signing certificate. Replacing it needs --new --rotate."
            [ -f "$kept" ] || stop "$missing"
            printf 'Every installed copy will refuse updates signed with a new certificate unless it already lists it as a spare.\nType rotate to make a new one anyway: '
            read -r answer
            [ "$answer" = rotate ] || stop "Nothing done."
            mv "$kept" "$kept.replaced-$(date +%Y%m%d%H%M%S)"
        else
            [ ! -e "$kept" ] || stop "$kept already exists but the fork has no secret: run --environment signing instead."
        fi
        password=$(openssl rand -hex 24)
        make "$kept" "$password"
        security add-generic-password -U -a "$USER" -s $item -w "$password"
        upload "$kept" "$password" signing
        echo "A new certificate signs releases. Change the leaf literal in the workflow and scripts to the SHA-1 below."
        finish "$kept" "$password";;
    *)
        stop "Unknown option $1. Run it without arguments for help.";;
esac
