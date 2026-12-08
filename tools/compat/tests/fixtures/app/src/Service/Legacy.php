<?php

declare(strict_types=1);

namespace App\Service {

    use Doctrine\DBAL\Types\Type;
    use Doctrine\ORM\Tools\Setup;

    final class Legacy
    {
        public function configure(): string
        {
            // Setup a été retiré d'ORM 3 : écart attendu.
            return Setup::class . $this->label(type: 'x');
        }

        // Homonyme d'une méthode Doctrine : reste une méthode de l'application.
        public function persist(object $entity): void
        {
        }

        private function label(string $type): string
        {
            $this->persist($this);

            return $type;
        }
    }
}
