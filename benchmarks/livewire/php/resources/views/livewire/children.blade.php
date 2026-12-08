<div>
    <h1>Children</h1>
    <ul>
        @foreach (range(1, 20) as $number)
        <li wire:key="child-{{ $number }}"><livewire:child :number="$number" :key="'child-'.$number" /></li>
        @endforeach
    </ul>
</div>
