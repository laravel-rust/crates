# FrankenPHP 1.14.1 with PHP 8.3.37 on Debian trixie, pinned by digest: the server of Laravel Octane's FrankenPHP
# driver, run with the application mounted at the same path as on the host.
FROM dunglas/frankenphp:1.14.1-php8.3.37-trixie@sha256:5fcd6467b00292591b93d8ed8a6e9799732c7c596d738758b45be52f1f9e7593

# Octane's frankenphp command needs pcntl. PHP starts from php.ini-production, as PHP-FPM's packages do, with the
# benchmark's settings on top.
RUN install-php-extensions pcntl opcache \
    && cp "$PHP_INI_DIR/php.ini-production" "$PHP_INI_DIR/php.ini"

COPY conf/php.d/zz-bench.ini $PHP_INI_DIR/conf.d/zz-bench.ini
