# QPM2 imports manifests verbatim. Reuse the game target it resolved for Lapiz.
file(READ "mod.json" manifest)
string(JSON game_id GET "${manifest}" packageId)
string(JSON game_version GET "${manifest}" packageVersion)
configure_file("mod.tests.json" "build/mod.tests.json")
