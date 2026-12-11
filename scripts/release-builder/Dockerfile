FROM ubuntu:24.04@sha256:562111b88caa79c71391c0c4d3c2114a7d5c35915c20561fd893cb1e07929e6b
COPY archives.tsv packages.tsv /usr/local/share/retromount/
RUN --network=none --mount=type=bind,from=ubuntu-packages,target=/packages,ro \
    cd /packages \
 && awk -F'[/\t]' '{print $1 "  " $NF}' /usr/local/share/retromount/archives.tsv > /tmp/archives.sha256 \
 && sha256sum -c /tmp/archives.sha256 \
 && test "$(ls -A | wc -l)" = "$(wc -l < /tmp/archives.sha256)" \
 && apt-get install -y --no-install-recommends /packages/*.deb \
 && dpkg-query -W > /tmp/packages.tsv \
 && diff -u /usr/local/share/retromount/packages.tsv /tmp/packages.tsv
