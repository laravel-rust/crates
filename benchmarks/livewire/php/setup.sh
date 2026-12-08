#!/usr/bin/env bash
# Builds the PHP application: a fresh Laravel 12 skeleton with livewire/livewire 3.8.13 and laravel/octane, this
# directory's components, views and routes laid over it, the benchmark's SQLite database, and a production install.
#
#   setup.sh TARGET_DIR FRANKENPHP_IMAGE
#
# FRANKENPHP_IMAGE is the image built from frankenphp.Dockerfile. octane:install runs in it, where it finds the
# frankenphp binary instead of downloading one.
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
target="$1"
image="$2"

export COMPOSER_NO_INTERACTION=1

composer create-project --prefer-dist "laravel/laravel:^12.0" "$target"
cd "$target"
composer require --prefer-dist "livewire/livewire:3.8.13" "laravel/octane:^2.0"

cp -R "$here/app/." app/
cp -R "$here/resources/." resources/
cp "$here/routes/web.php" routes/web.php

python3 "$here/../scripts/make_db.py" "$target/database/bench.sqlite"

set_env() {
    if grep -q "^$1=" .env; then
        sed -i "s|^$1=.*|$1=$2|" .env
    else
        echo "$1=$2" >> .env
    fi
}
set_env APP_ENV production
set_env APP_DEBUG false
set_env APP_URL http://127.0.0.1
set_env LOG_LEVEL error
set_env DB_CONNECTION sqlite
set_env DB_DATABASE "$target/database/bench.sqlite"
set_env SESSION_DRIVER file
set_env CACHE_STORE file
set_env QUEUE_CONNECTION sync

docker run --rm --user "$(id -u):$(id -g)" -v "$target:$target" -w "$target" "$image" \
    php artisan octane:install --server=frankenphp --no-interaction

composer install --prefer-dist --no-dev --classmap-authoritative
php artisan optimize

# Both PHP servers write sessions here: PHP-FPM as this user, FrankenPHP's container as root.
chmod -R a+rwX storage bootstrap/cache
