<?php

namespace App\Livewire;

use Livewire\Attributes\Layout;
use Livewire\Attributes\Title;
use Livewire\Component;

/** A page whose view renders twenty `child` components. */
#[Layout('components.layouts.app')]
#[Title('Children')]
class Children extends Component
{
    public function render()
    {
        return view('livewire.children');
    }
}
