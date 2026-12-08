<?php

namespace App\Livewire;

use Livewire\Component;

class Child extends Component
{
    public int $number = 0;

    public bool $done = false;

    public function toggle(): void
    {
        $this->done = ! $this->done;
    }

    public function render()
    {
        return view('livewire.child');
    }
}
