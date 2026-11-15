# Run release 3f9a1c0d2b4e by hand

Funade wrote the files in this folder and is not needed to run them.
Run these commands from this folder.

The Compose file reads these variables from the environment:

    API_KEY
    DB_PASSWORD
    MIGRATE_EXIT
    VERSION
    WORKER_CMD

Start it:

    docker network create funade-shop-prod
    docker volume create shop-prod_db-data
    docker compose -p shop-prod -f compose.json up -d db migrate worker
    docker compose -p shop-prod-3f9a1c0d2b4e -f compose.json up -d --no-deps web

Send traffic to it:

    caddy reload --config Caddyfile
