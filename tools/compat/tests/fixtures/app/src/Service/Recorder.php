<?php

declare(strict_types=1);

namespace App\Service;

use App\Repository\ItemRepository;
use Doctrine\DBAL\{Connection, ParameterType as Type};
use Doctrine\DBAL\Exception\UniqueConstraintViolationException;
use Doctrine\ORM\EntityManagerInterface as Manager;

final class Recorder
{
    public function __construct(
        private readonly Manager $em,
        private readonly Connection $connection,
        private readonly ItemRepository $items,
        private readonly Journal $journal,
    ) {
    }

    public function record(object $entity): void
    {
        try {
            $this->em->persist($entity);
            $this->em->flush();
        } catch (UniqueConstraintViolationException) {
            $this->journal->close();
        }
        if ($entity instanceof \Doctrine\ORM\Proxy\InternalProxy) {
            $this->connection->executeStatement('SELECT 1', [], [Type::INTEGER]);
        }
        $this->items->findAll();
        $collection = new \Doctrine\Common\Collections\ArrayCollection();
        $collection->count();
    }
}

final class Journal
{
    public function close(): void
    {
    }
}
