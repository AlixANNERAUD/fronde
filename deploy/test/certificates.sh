#!/bin/bash
# Run in a fresh private directory. Only tls/ goes to the one-off pairing container.
set -euo pipefail
umask 077
cd "${1:?pass a disposable directory}"
mkdir tls issuer
openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -days 1 \
  -subj '/CN=Fronde pairing test CA' -addext 'basicConstraints=critical,CA:TRUE' \
  -addext 'keyUsage=critical,keyCertSign' -keyout issuer/ca.key -out tls/ca.pem
openssl req -new -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes \
  -subj '/CN=127.0.0.1' -keyout tls/server.key -out issuer/server.csr
openssl x509 -req -in issuer/server.csr -CA tls/ca.pem -CAkey issuer/ca.key -set_serial 2 -days 1 \
  -extfile <(printf '%s\n' 'basicConstraints=critical,CA:FALSE' 'extendedKeyUsage=serverAuth' \
    'subjectAltName=IP:127.0.0.1') -out tls/server.pem
