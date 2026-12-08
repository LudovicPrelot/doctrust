<?php

declare(strict_types=1);

namespace Fixture\Edge;

use function array_map;
use function Other\{first, second};

#[Attr(new class {})]
final readonly class Named
{
    public function method(): object
    {
        $a = new class () {
            public function inner(): void {}
        };
        $b = new readonly class {};
        $c = new #[Attr] class {};
        $d = Named::class;
        $e = self::enum();
        $f = fn () => "{$d}";

        return call(class: $d, other: $a);
    }

    public static function enum(): string
    {
        return 'x';
    }
}

interface Contract
{
    public function method(): object;
}

trait Helper
{
    public function help(): void {}
}

enum Backed: string
{
    case One = 'one';
}

enum Pure
{
    case Two;
}

if (!function_exists('Fixture\Edge\conditional')) {
    function conditional(): void {}
}

function &byReference(): array
{
    static $x = [];

    return $x;
}
