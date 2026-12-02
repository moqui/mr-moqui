#!/bin/sh
# The test CA and certificates of the s2s tests (s2s/tests.rs). Run from this directory to make them again; the CA's
# key is thrown away. a.example has only the serverAuth EKU (as Let's Encrypt issues now), b.example both; self.pem is
# a self-signed certificate for a.example that no root trusts.
set -e
tmp=$(mktemp -d)
openssl genpkey -algorithm EC -pkeyopt ec_paramgen_curve:P-256 -out "$tmp/ca.key"
openssl req -x509 -new -key "$tmp/ca.key" -sha256 -days 36500 -subj "/CN=MR Moqui s2s test CA" \
    -addext "basicConstraints=critical,CA:TRUE" -addext "keyUsage=critical,keyCertSign,cRLSign" -out ca.pem
leaf() { # name eku
    openssl genpkey -algorithm EC -pkeyopt ec_paramgen_curve:P-256 -out "$1.key"
    openssl req -new -key "$1.key" -subj "/CN=$1.example" -out "$tmp/$1.csr"
    printf 'basicConstraints=critical,CA:FALSE\nkeyUsage=critical,digitalSignature\nextendedKeyUsage=%s\nsubjectAltName=DNS:%s.example\n' "$2" "$1" > "$tmp/$1.ext"
    openssl x509 -req -in "$tmp/$1.csr" -CA ca.pem -CAkey "$tmp/ca.key" -CAserial "$tmp/ca.srl" -CAcreateserial -days 36500 -sha256 \
        -extfile "$tmp/$1.ext" -out "$1.pem"
}
leaf a serverAuth
leaf b serverAuth,clientAuth
openssl genpkey -algorithm EC -pkeyopt ec_paramgen_curve:P-256 -out self.key
openssl req -x509 -new -key self.key -sha256 -days 36500 -subj "/CN=a.example" \
    -addext "basicConstraints=critical,CA:FALSE" -addext "extendedKeyUsage=serverAuth,clientAuth" \
    -addext "subjectAltName=DNS:a.example" -out self.pem
rm -rf "$tmp"
