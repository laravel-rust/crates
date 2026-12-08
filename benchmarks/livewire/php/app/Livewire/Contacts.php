<?php

namespace App\Livewire;

use App\Models\Contact;
use Livewire\Attributes\Layout;
use Livewire\Attributes\Title;
use Livewire\Component;

#[Layout('components.layouts.app')]
#[Title('Contacts')]
class Contacts extends Component
{
    public string $search = '';

    public function render()
    {
        // The same query as the Rust component's: name or email like %search%, by id, 25 rows.
        $contacts = Contact::query()
            ->when($this->search !== '', fn ($query) => $query->where(fn ($query) => $query
                ->where('name', 'like', "%{$this->search}%")
                ->orWhere('email', 'like', "%{$this->search}%")))
            ->orderBy('id')
            ->limit(25)
            ->get();

        return view('livewire.contacts', ['contacts' => $contacts]);
    }
}
