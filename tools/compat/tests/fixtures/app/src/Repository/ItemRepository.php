<?php

declare(strict_types=1);

namespace App\Repository;

use App\Entity\Item;
use Doctrine\Bundle\DoctrineBundle\Repository\ServiceEntityRepository;
use Doctrine\Persistence\ManagerRegistry;

final class ItemRepository extends ServiceEntityRepository
{
    public function __construct(ManagerRegistry $registry)
    {
        parent::__construct($registry, Item::class);
    }

    /** @return list<Item> */
    public function recent(): array
    {
        $this->getEntityManager()->getConnection();

        return $this->createQueryBuilder('i')->getQuery()->getResult();
    }

    public function contains(int $id): bool
    {
        return self::contains($id);
    }
}
