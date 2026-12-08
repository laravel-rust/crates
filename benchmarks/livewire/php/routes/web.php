<?php

use App\Livewire\Children;
use App\Livewire\ContactForm;
use App\Livewire\Contacts;
use App\Livewire\Counter;
use Illuminate\Support\Facades\Route;

Route::get('/counter', Counter::class);
Route::get('/contacts', Contacts::class);
Route::get('/form', ContactForm::class);
Route::get('/children', Children::class);

// Not measured: the benchmark asks each PHP server, once it has started, which settings its PHP really runs with.
Route::get('/bench-php', function () {
    $keys = [
        'memory_limit', 'max_execution_time', 'output_buffering', 'zend.assertions', 'error_reporting',
        'display_errors', 'realpath_cache_size', 'realpath_cache_ttl', 'pcre.jit', 'opcache.enable',
        'opcache.validate_timestamps', 'opcache.jit', 'opcache.jit_buffer_size', 'opcache.memory_consumption',
        'opcache.interned_strings_buffer', 'opcache.max_accelerated_files', 'opcache.save_comments', 'opcache.preload',
    ];
    $status = function_exists('opcache_get_status') ? opcache_get_status(false) : false;

    return response()->json([
        'version' => PHP_VERSION,
        'sapi' => PHP_SAPI,
        'zts' => PHP_ZTS === 1,
        'ini' => array_combine($keys, array_map(fn ($key) => ini_get($key), $keys)),
        'opcache_enabled' => is_array($status) && $status['opcache_enabled'],
        'jit' => is_array($status) ? ($status['jit'] ?? null) : null,
    ]);
});
