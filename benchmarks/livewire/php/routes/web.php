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
