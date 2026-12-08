<div>
    <input type="search" id="search" wire:model.live="search" placeholder="Search contacts">
    <table>
        <thead>
            <tr><th>Name</th><th>Email</th><th>Company</th></tr>
        </thead>
        <tbody>
            @foreach ($contacts as $contact)
            <tr wire:key="contact-{{ $contact->id }}">
                <td>{{ $contact->name }}</td>
                <td>{{ $contact->email }}</td>
                <td>{{ $contact->company }}</td>
            </tr>
            @endforeach
        </tbody>
    </table>
</div>
